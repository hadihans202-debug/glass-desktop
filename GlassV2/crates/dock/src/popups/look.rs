//! Quick Look: one file of the stack, large. A video or a sound plays in it, and the arrows
//! slide to the file before or after.
use super::*;
use glass_sys::desktop::dock::player::{Clip, Layer, Now};
use glass_ui::{Align, Role};

/// The stack's window: the largest look there is (a video among other files).
pub(super) const BIG: [u32; 2] = [680, 482];
/// The still card, and a video's picture.
const STILL: [u32; 2] = [340, 328];
const STAGE: [u32; 2] = [640, 360];
/// A sound's picture (its cover) is square at most.
const COVER: u32 = 264;
/// "3 of 12" and its arrows.
const TOP: u32 = 40;
const COUNT: usize = 70;
const PLAY: usize = 71;
pub(super) const SEEK: usize = 72;
const FILL: usize = 73;
const RAIL: usize = 74;
const TIME: usize = 75;
const PLAYING: usize = 76;
const PAUSED: usize = 77;
const SORRY: usize = 78;
/// "Rust, 214 lines, 8 KB" under a text.
const FACTS: usize = 79;
/// "Copy" under a lifted piece, and what is said in place of the name.
pub(super) const COPY: usize = 80;
const SAID: usize = 81;
/// The layers of file `i`'s lifted piece and of its text.
const LIFT: usize = 3000;
const TEXT: usize = 20_000;
/// The room over a text (its name) and under it (its facts).
const NAMED: u32 = 28;
/// The look's own arrows: other layers than the stack's page buttons, so they fade in their
/// places and never cross the picture.
const LEFT: usize = 33;
const RIGHT: usize = 34;
/// The glass sheet under a still picture, and the file's name, of file `i` on the page.
const SHEET: usize = 400;
const NAME: usize = 900;
/// Its video, and the frame that rounds the video's corners.
const VIDEO: usize = 500;
const ROUND: usize = 1000;
/// Its picture's place, the same layer in the stack and in the look.
pub(super) const PLACE: usize = 600;
/// What grows inside that place (`Panel::grow`): a fresh layer each time it does.
const GROWS: usize = 1100;
/// The page icon of a file with no picture.
const PAPER: usize = 700;
const SIGN: usize = 1500;
/// A scrub under way shows a new picture this often; the last place always comes.
const SCRUB: Duration = Duration::from_millis(120);
/// A player says its old place for a moment after a seek.
const SETTLED: Duration = Duration::from_millis(250);

pub(super) fn lifted(i: usize) -> usize {
    LIFT + i * lift::KEYS
}
pub(super) fn text(i: usize) -> usize {
    TEXT + i * text::KEYS
}
/// The room of a text.
pub(super) const READ: [u32; 2] = STAGE;
/// What the file on show needs besides its picture.
#[derive(Default, Clone, Copy)]
pub(super) struct Show<'a> {
    pub reel: Option<&'a Reel>,
    pub text: Option<&'a text::Reader>,
    pub lift: Option<&'a lift::Lift>,
}
/// Whether this file plays, by its name: Some(true) is a video, Some(false) sound.
fn plays(path: &Path) -> Option<bool> {
    let end = path.extension()?.to_str()?.to_lowercase();
    match end.as_str() {
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "3gp" | "mpg" | "mpeg"
        | "m2ts" | "mts" | "flv" | "ogv" | "vob" => Some(true),
        "mp3" | "m4a" | "aac" | "wav" | "wma" | "flac" | "ogg" | "opus" | "m4b" | "mka" | "aif"
        | "aiff" => Some(false),
        _ => None,
    }
}
/// What a look needs of a player. Dropping it ends the sound and frees everything.
pub(super) trait Player {
    fn now(&self) -> Now;
    fn play(&self);
    fn pause(&self);
    fn seek(&self, to: f64);
    fn show(&self, layer: &Layer);
}
impl Player for Clip {
    fn now(&self) -> Now {
        Clip::now(self)
    }
    fn play(&self) {
        Clip::play(self)
    }
    fn pause(&self) {
        Clip::pause(self)
    }
    fn seek(&self, to: f64) {
        Clip::seek(self, to)
    }
    fn show(&self, layer: &Layer) {
        let _ = Clip::show(self, layer);
    }
}
pub(super) type Start = fn(&Path, bool) -> Box<dyn Player>;
/// Windows' own player. No test ever gets one.
pub(super) fn windows(path: &Path, video: bool) -> Box<dyn Player> {
    if cfg!(test) {
        unreachable!("a test plays nothing")
    }
    Box::new(Clip::new(path, video, preview::wake()))
}
/// The file playing in the look.
pub(super) struct Reel {
    path: PathBuf,
    video: bool,
    player: Box<dyn Player>,
    now: Now,
    /// Where the pointer holds the scrubber (0 to 1).
    drag: Option<f32>,
    sought: Option<Instant>,
    /// The words last drawn, and whether the bar must be told where it is.
    time: String,
    stale: bool,
}
impl Reel {
    fn new(path: &Path, video: bool, start: Start) -> Self {
        let player = start(path, video);
        player.play();
        Self {
            path: path.into(),
            video,
            now: player.now(),
            player,
            drag: None,
            sought: None,
            time: String::new(),
            stale: true,
        }
    }
    /// Reads the player again; true: the card looks different now.
    fn poll(&mut self) -> bool {
        let mut next = self.player.now();
        if self.sought.is_some_and(|t| t.elapsed() < SETTLED) {
            next.at = self.now.at;
        }
        // Sound runs and there is still no picture: Windows lacks this video's decoder and says
        // nothing about it.
        if self.video && next.ready && next.size == [0, 0] && (next.at >= 0.5 || self.now.failed) {
            if !self.now.failed {
                self.player.pause();
            }
            (next.failed, next.playing) = (true, false);
        }
        let was = std::mem::replace(&mut self.now, next);
        let face = |n: Now| (n.ready, n.failed, n.playing, n.size, n.length as u64);
        let changed = face(was) != face(next);
        self.stale |= changed || (was.at - next.at).abs() > 1.5;
        changed
    }
    fn toggle(&mut self) {
        if self.now.playing {
            self.player.pause()
        } else {
            self.player.play()
        }
    }
    /// The screen is off: nothing plays on unseen.
    fn rest(&self, dark: bool) {
        if dark && self.now.playing {
            self.player.pause()
        }
    }
    fn seek(&mut self, part: f32) {
        let to = f64::from(part) * self.now.length;
        self.player.seek(to);
        self.now.at = to;
        self.sought = Some(Instant::now());
        self.stale = true;
    }
    fn part(&self) -> f32 {
        self.drag.unwrap_or(if self.now.length > 0. {
            (self.now.at / self.now.length).clamp(0., 1.) as f32
        } else {
            0.
        })
    }
    fn words(&self) -> String {
        let all = self.now.length;
        if !self.now.ready {
            String::new()
        } else if all > 0. {
            let at = self.drag.map_or(self.now.at, |f| f64::from(f) * all);
            format!("{} / {}", clock(at), clock(all))
        } else {
            clock(self.now.at)
        }
    }
    /// Until the next second is due; nothing wakes for one that stands still.
    fn wait(&self) -> Duration {
        if self.now.ready && self.now.playing && self.drag.is_none() {
            Duration::from_secs_f64(1.01 - self.now.at.max(0.).fract())
        } else {
            IDLE
        }
    }
}
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.) as u64;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}
fn time(ui: &Ui, words: &str) -> Result<Node> {
    let label = ui.label(words, 12., 500, 132, true, soft())?;
    Ok(label.fixed_width(132, Align::End)?.keyed(TIME))
}
/// The largest `w` by `h` in the same shape that fits `room`.
fn fit([w, h]: [u32; 2], room: [u32; 2]) -> [u32; 2] {
    let k = f64::min(
        f64::from(room[0]) / f64::from(w.max(1)),
        f64::from(room[1]) / f64::from(h.max(1)),
    );
    [w, h].map(|v| ((f64::from(v) * k) as u32).max(1))
}
/// The picture of file `i`, in the stack and in the look: one place that moves from one to the
/// other, and what grows in it. `film`: a video's frame, with a layer of this size for its picture.
pub(super) fn art(
    image: Option<&Image>,
    (i, base, turn): (usize, usize, usize),
    [w, h]: [u32; 2],
    film: Option<Option<[u32; 2]>>,
) -> Result<Node> {
    let clear = |w, h| Node::leaf(w, h, Paint::Empty).map(Node::transparent);
    let mut inside = vec![];
    if let Some(img) = image {
        let picture = Paint::Image {
            width: img.width,
            height: img.height,
            bgra: img.pixels.clone(),
        };
        let picture = Node::leaf(w, h, picture)?.keyed(base + 100 + i);
        inside.push((0, 0, picture));
    }
    if let Some(film) = film {
        if film.is_some() {
            inside.push((0, 0, clear(w, h)?.keyed(base + VIDEO + i)));
        }
        let round = Paint::Rect {
            argb: 0,
            radius: 14.,
            border: None,
        };
        let round = Node::leaf(w, h, round)?
            .continuous(true)
            .keyed(base + ROUND + i)
            .entering(Appear::NONE)
            .leaving(Appear::NONE)
            .with_children(inside)?;
        inside = vec![(0, 0, round)];
    }
    placed(clear(w, h)?.with_children(inside)?, PLACE, (i, base, turn))
}
/// `inside` as what grows in the place of file `i` (`PLACE`, or `PAPER` for a page icon).
fn placed(inside: Node, kind: usize, (i, base, turn): (usize, usize, usize)) -> Result<Node> {
    let (w, h) = inside.size();
    let grows = inside
        .keyed(base + grows(kind, turn) + i)
        .entering(Appear::NONE)
        .leaving(Appear::NONE);
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(base + kind + i)
        .with_children(vec![(0, 0, grows)])?)
}
fn grows(kind: usize, turn: usize) -> usize {
    GROWS + 2 * (kind - PLACE) + 100 * (turn % 2)
}
/// The page icon of a file with no picture; it melts into the picture if one still comes.
pub(super) fn paper(ui: &Ui, at: (usize, usize, usize), size: f32) -> Result<Node> {
    let icon = ui.symbol('\u{e8a5}', size, pick(0xffafd4ff, 0xff0a5cc0))?;
    let (w, h) = icon.size();
    let icon = icon.keyed(at.1 + SIGN + at.0);
    let inside = Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, icon)])?;
    // (the usual exit is slow enough at first for the picture to come up over it)
    Ok(placed(inside, PAPER, at)?.leaving(Appear::EXIT))
}
/// How far a spring that began at rest is from its end, 1 to 0, `t` seconds on.
fn left(t: f32, (period, damping): (f32, f32)) -> f32 {
    let w = std::f32::consts::TAU / period;
    let (a, b) = (w * damping, w * (1. - damping * damping).max(0.).sqrt());
    let k = if b == 0. { t } else { (b * t).sin() / b };
    ((b * t).cos() + a * k) * (-a * t).exp()
}
/// A picture on its way between the stack and the look: since when, from what scale.
pub(super) struct Growth {
    place: usize,
    since: Instant,
    from: [f32; 2],
}
/// File `i` of the page, large. `slide`: 1 comes from the right and leaves to the left, -1 the
/// other way, 0 does neither.
pub(super) fn card(
    ui: &Ui,
    (i, file): (usize, &Entry),
    head: &Head,
    show: Show,
    slide: f32,
    base: usize,
) -> Result<Node> {
    let mut parts = vec![];
    let top = if head.total > 1 { TOP } else { 0 };
    let reel = show.reel;
    let text = show.text.filter(|t| reel.is_none() && t.expects());
    let (stage, sheet) = match reel {
        Some(r) if r.video => (STAGE, false),
        Some(_) => ([STAGE[0], COVER], true),
        None if text.is_some() => (STAGE, false),
        None => ([300, 268], true),
    };
    let (w, x, cell_h) = match reel {
        Some(_) => (BIG[0], 20, stage[1] + 28),
        None if text.is_some() => (BIG[0], 20, NAMED + stage[1] + 28),
        None => (STILL[0], 20, 298),
    };
    let h = top
        + if reel.is_some() {
            cell_h + 54
        } else if text.is_some() {
            cell_h + 20
        } else {
            STILL[1]
        };
    // The controls keep their places through a step, so they never slide.
    let late = Appear {
        ms: 160.,
        delay: if slide == 0. { 220. } else { 0. },
        scale: 1.,
        ..Appear::ENTER
    };
    // The picture comes first, from its tile; what goes with it fades in once it lands. A step to
    // the next file brings all of it in together.
    let with = |n: Node| {
        if slide == 0. {
            return n.entering(late).leaving(QUICK);
        }
        n.entering(Appear {
            ms: 260.,
            offset: [72. * slide, 0.],
            scale: 1.,
            ..Appear::ENTER
        })
        .leaving(Appear {
            offset: [-48. * slide, 0.],
            scale: 1.,
            ..Appear::EXIT
        })
    };
    let film = reel
        .filter(|r| r.video && r.now.ready && !r.now.failed && r.now.size[0] * r.now.size[1] > 0)
        .map(|r| fit(r.now.size, STAGE));
    let art_room = match text {
        // (beside its name)
        Some(_) => [18, 18],
        None if sheet => [252, 252],
        None => STAGE,
    };
    // Under a video its picture has the video's own shape, so nothing of it looks out.
    let shape = film.or(file
        .image
        .as_ref()
        .map(|img| fit([img.width, img.height], art_room)));
    let size = shape.unwrap_or(art_room);
    // The picture itself waits for nothing: it grows out of its tile, or slides with a step.
    let slid = |n: Node| if slide == 0. { n } else { with(n) };
    let at = |[w, h]: [u32; 2]| {
        (
            x + stage[0].saturating_sub(w) / 2,
            top + 10 + stage[1].saturating_sub(h) / 2,
        )
    };
    let paper = match shape {
        Some(_) => None,
        None => {
            let size = if text.is_some() { 15. } else { 108. };
            Some(paper(ui, (i, base, head.turn), size)?)
        }
    };
    let name = file.path.file_name().unwrap_or_default().to_string_lossy();
    let name = ui.label(&name, 12., 500, stage[0] - 40, false, ink())?;
    let (lw, lh) = name.size();
    let name = name.keyed(base + NAME + i);
    let place = top + 10 + cell_h - 20;
    if sheet {
        let [w, h] = paper.as_ref().map_or(size, |p| [p.size().0, p.size().1]);
        // The lit edge's corner: 6 outside the content. The sheet's soft shadow lies round that.
        let (sx, sy) = at([w + 12, h + 16]);
        let clear = Node::leaf(w, h, Paint::Empty)?.transparent();
        let glass = clear.preview_sheet(base + SHEET + i)?;
        let reach = glass_ui::SHADOW_REACH;
        parts.push((sx - reach, sy - reach, with(glass)));
        if let Some(icon) = paper {
            parts.push((sx + 6, sy + 6, slid(icon)));
        } else {
            let picture = art(file.image.as_ref(), (i, base, head.turn), size, None)?;
            parts.push((sx + 6, sy + 6, slid(picture)));
            if let Some(l) = show.lift
                && let Some(layers) = l.layers(size, base + lifted(i))?
            {
                let to = |v: u32| v + 6 - lift::MARGIN;
                parts.push((to(sx), to(sy), layers));
            }
        }
    } else if let Some(t) = text {
        // The file's own sign goes from its tile to its name, over the text.
        let sign = match paper {
            Some(icon) => icon,
            None => art(file.image.as_ref(), (i, base, head.turn), size, None)?,
        };
        let (iw, ih) = sign.size();
        let left = x + (stage[0] - iw - 7 - lw) / 2;
        parts.push((left, top + 10 + 10u32.saturating_sub(ih / 2), slid(sign)));
        parts.push((
            left + iw + 7,
            top + 10 + 20u32.saturating_sub(lh) / 2,
            with(name.clone()),
        ));
        if let Some(facts) = t.facts() {
            // It fades in when it is read, once the card has room for it.
            let late = Appear {
                ms: 150.,
                delay: t.delay(),
                ..late
            };
            let comes = |n: Node| match slide {
                0. => n.entering(late).leaving(QUICK),
                _ => with(n),
            };
            let words = ui.label(&facts, 12., 500, stage[0], true, soft())?;
            let (fw, fh) = words.size();
            parts.push((
                x + (stage[0] - fw) / 2,
                place + 8 + 20u32.saturating_sub(fh) / 2,
                comes(words.keyed(base + FACTS)),
            ));
            let body = t.body(ui, base + self::text(i), WORN.get())?;
            parts.push((x, top + 10 + NAMED, comes(body)));
        }
    } else {
        if let Some(icon) = paper {
            let (ix, iy) = at([icon.size().0, icon.size().1]);
            parts.push((ix, iy, slid(icon)));
        }
        let picture = art(file.image.as_ref(), (i, base, head.turn), size, Some(film))?;
        let (ix, iy) = at(size);
        parts.push((ix, iy, slid(picture)));
    }
    let middle = |n: Node| {
        let (w, h) = n.size();
        (
            x + stage[0].saturating_sub(w) / 2,
            (place + 10).saturating_sub(h / 2),
            n,
        )
    };
    if let Some(words) = show.lift.and_then(lift::Lift::pill) {
        let rises = Appear {
            ms: 120.,
            offset: [0., 6.],
            scale: 1.,
            curve: Curve::Out,
            ..Appear::ENTER
        };
        let copy = pill(ui, base + COPY, words, words)?;
        parts.push(middle(copy.entering(rises).leaving(QUICK)));
    } else if let Some(words) = show.lift.and_then(lift::Lift::words) {
        let words = ui.label(words, 12., 500, stage[0] - 6, false, ink())?;
        let quick = Appear {
            ms: 120.,
            scale: 1.,
            ..Appear::ENTER
        };
        parts.push(middle(
            words.keyed(base + SAID).entering(quick).leaving(QUICK),
        ));
    } else if text.is_none() {
        parts.push(middle(with(name)));
    }
    let clear = Paint::Rect {
        argb: 0,
        radius: 0.,
        border: None,
    };
    // The place that takes the pointer; what is drawn there are layers of their own.
    let cell = Node::leaf(stage[0], cell_h, Paint::Empty)?
        .transparent()
        .keyed(base + 10 + i);
    parts.push((x, top + 10, cell));
    if top > 0 {
        let at = head.page * PAGE + i + 1;
        let words = format!("{at} of {}", head.total);
        let words = ui.label(&words, 13., 600, 160, true, ink())?;
        let (cw, ch) = words.size();
        parts.push((
            (w - cw) / 2,
            8 + 30u32.saturating_sub(ch) / 2,
            words.keyed(base + COUNT).entering(late).leaving(QUICK),
        ));
        if at > 1 {
            let back = pill(ui, LEFT, "\u{2039}", "Previous file")?;
            parts.push((12, 8, back.entering(late).leaving(QUICK)));
        }
        if at < head.total {
            let next = pill(ui, RIGHT, "\u{203a}", "Next file")?
                .entering(late)
                .leaving(QUICK);
            parts.push((w - 12 - next.size().0, 8, next));
        }
    }
    if let Some(r) = reel {
        let y = top + 10 + cell_h + 6;
        if r.now.failed {
            let words = if r.now.online {
                "This file is only online"
            } else {
                "Windows cannot play this file"
            };
            let words = ui.label(words, 13., 500, 400, false, soft())?;
            let (lw, lh) = words.size();
            parts.push((
                (w - lw) / 2,
                y + 32u32.saturating_sub(lh) / 2,
                words.keyed(base + SORRY),
            ));
        } else {
            let (key, glyph, name) = if r.now.playing {
                (PLAYING, '\u{e769}', "Pause")
            } else {
                (PAUSED, '\u{e768}', "Play")
            };
            let sign = ui.symbol(glyph, 16., ink())?;
            let (sw, sh) = sign.size();
            let button = Node::leaf(32, 32, clear.clone())?
                .keyed(base + PLAY)
                .accessible(name, Role::Button)
                .entering(late)
                .leaving(QUICK)
                .with_children(vec![(
                    32u32.saturating_sub(sw) / 2,
                    32u32.saturating_sub(sh) / 2,
                    sign.keyed(base + key),
                )])?;
            parts.push((20, y, button));
            let bar = |argb| {
                Node::leaf(
                    448,
                    4,
                    Paint::Rect {
                        argb,
                        radius: 2.,
                        border: None,
                    },
                )
            };
            parts.push((
                64,
                y,
                Node::leaf(448, 32, Paint::Empty)?
                    .transparent()
                    .keyed(base + SEEK)
                    .accessible("Position", Role::Slider),
            ));
            let rail = bar(ink() & 0xffffff | 0x40000000)?;
            parts.push((
                64,
                y + 14,
                rail.keyed(base + RAIL).entering(late).leaving(QUICK),
            ));
            let fill = bar(ink())?
                .keyed(base + FILL)
                .entering(late)
                .leaving(QUICK)
                .filled(r.part())?;
            parts.push((64, y + 14, fill));
            let time = time(ui, &r.words())?.entering(late).leaving(QUICK);
            parts.push((w - 20 - 132, y + (32 - time.size().1) / 2, time));
        }
    }
    parts.insert(0, (0, 0, plate(w, h)?.keyed(base + 1)));
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(base + 2)
        .with_children(parts)?)
}
/// The layers of a look that take the pointer; the arrow keys step from the file itself.
pub(super) fn keys(file: usize) -> Vec<usize> {
    // ("Copy" lies over the file's own place; a scrolled text answers for it)
    let text = text::Reader::target(text(file));
    vec![LEFT, COPY, 10 + file, RIGHT, PLAY, SEEK, text]
}
/// The same event for the layer that `to` says.
fn turned(event: Event, to: impl Fn(usize) -> usize) -> Event {
    match event {
        Event::Hover(key) => Event::Hover(key.map(to)),
        Event::Focus(key) => Event::Focus(to(key)),
        Event::Press(key) => Event::Press(to(key)),
        Event::Activate(key) => Event::Activate(to(key)),
        Event::Context(key) => Event::Context(to(key)),
        Event::Wheel(key, by) => Event::Wheel(to(key), by),
        Event::Drag(key, x, y) => Event::Drag(to(key), x, y),
        Event::Release(key) => Event::Release(to(key)),
        event => event,
    }
}
impl Panel<'_> {
    /// How large the chosen file's picture (or page icon) lies in its place now (px), to grow
    /// from, and the key of that place.
    pub(super) fn seat(&self) -> Option<(usize, [f32; 2])> {
        let i = self.choice?;
        [PAPER + i, PLACE + i].into_iter().find_map(|key| {
            let size = self.host.layer(key).ok()?.Size().ok()?;
            Some((key, [size.X, size.Y]))
        })
    }
    /// The card is drawn: the picture in the look and in its tile are one. It starts as large as
    /// it was seen last and goes to its new size on the spring that moves its place.
    pub(super) fn grow(
        &mut self,
        (place, was): (usize, [f32; 2]),
        now: [f32; 2],
        motion: Motion,
    ) -> Result<()> {
        // Turned round on the way: from the size it has come to.
        let seen = self.growth.take().filter(|g| g.place == place).map(|g| {
            let t = g.since.elapsed().as_secs_f32() * motion.speed;
            let left = left(t, motion.preset.params());
            g.from.map(|k| 1. + (k - 1.) * left)
        });
        let seen = seen.unwrap_or([1.; 2]);
        let from = [0, 1].map(|n| seen[n] * was[n] / now[n].max(1.));
        let layer = self
            .host
            .layer(grows(place - place % 100, self.turns) + place % 100)?;
        let mut whole = layer.Scale()?;
        (whole.X, whole.Y) = (from[0], from[1]);
        layer.SetScale(whole)?;
        glass_ui::Transform::new(layer)?.target([0.; 2], [1.; 2], motion)?;
        self.growth = Some(Growth {
            place,
            since: Instant::now(),
            from,
        });
        Ok(())
    }
    /// An event while a file is looked at; what it leaves is the stack's own.
    pub(super) fn looking(
        &mut self,
        ui: &Ui,
        event: Option<Event>,
        changed: &mut bool,
        motion: Motion,
    ) -> Result<Option<Event>> {
        let plays = self.reel.as_ref().is_some_and(|r| !r.now.failed);
        let cell = 10 + self.choice.unwrap_or(0);
        let own = |key| match key {
            LEFT => BACK,
            RIGHT => ON,
            key if key >= TEXT => cell,
            key => key,
        };
        let event = event.map(|e| turned(e, own));
        if let Some(Event::Wheel(_, by)) = event {
            self.read_on(text::Go::Wheel(by), motion)?;
        }
        let Some(event) = self.lifting(event, cell, changed, motion)? else {
            return Ok(None);
        };
        match event {
            Some(Event::Focus(key @ (BACK | ON)) | Event::Activate(key @ (BACK | ON))) => {
                *changed |= self.step(ui, key == ON, motion)?;
            }
            Some(Event::Activate(key)) if key == cell && std::mem::take(&mut self.held) => {
                self.down = None;
            }
            Some(Event::Character(32)) if plays => self.toggle(),
            Some(Event::Activate(key)) if plays && (key == cell || key == PLAY) => {
                self.down = None;
                self.toggle()
            }
            Some(Event::Press(SEEK) | Event::Drag(SEEK, ..)) => self.scrub(false)?,
            Some(Event::Activate(SEEK) | Event::Release(SEEK)) => self.scrub(true)?,
            Some(Event::Cancel) if self.reel.as_ref().is_some_and(|r| r.drag.is_some()) => {
                self.scrub(true)?
            }
            Some(Event::Focus(_) | Event::Press(BACK | ON | PLAY)) => {}
            event => return Ok(event),
        }
        Ok(None)
    }
    /// What a hold, a drag and a click do to the thing in the picture. None: the event is used.
    fn lifting(
        &mut self,
        event: Option<Event>,
        cell: usize,
        changed: &mut bool,
        motion: Motion,
    ) -> Result<Option<Option<Event>>> {
        let i = cell - 10;
        let Some([x, y, w, h]) = self.spot else {
            return Ok(Some(event));
        };
        let at = self.input.position();
        let part = [(at[0] - x as f32) / w as f32, (at[1] - y as f32) / h as f32];
        match event {
            Some(Event::Press(key)) if key == cell && self.lift.up() => {
                if self.lift.on_piece(part) {
                    self.lift.grab();
                    self.held = false;
                } else {
                    // (this click only lets it sink)
                    self.held = self.lift.sink(&mut self.host, lifted(i), 100 + i, motion)?;
                    *changed = true;
                }
            }
            Some(Event::Press(key)) if key == cell => {
                if let Some(f) = self.files.get(self.offset + i) {
                    self.lift.press(&f.path, part, [w, h]);
                }
                return Ok(Some(event));
            }
            Some(Event::Press(COPY)) => {}
            Some(Event::Activate(COPY)) => {
                self.lift.copy();
                *changed = true;
            }
            Some(Event::Drag(key, x, y))
                if key == cell && self.lift.pulled([x as f32, y as f32]) =>
            {
                self.down = None;
                self.lift.follow(&self.host, motion)?;
            }
            Some(Event::Activate(key) | Event::Release(key)) if key == cell => {
                if !self.lift.release() {
                    return Ok(Some(event));
                }
                self.lift.rest(&self.host, motion)?;
                (self.down, self.held) = (None, false);
            }
            Some(Event::Cancel) => {
                self.lift.release();
                self.lift.rest(&self.host, motion)?;
                return Ok(Some(event));
            }
            Some(Event::Close) if self.lift.sink(&mut self.host, lifted(i), 100 + i, motion)? => {
                *changed = true;
            }
            event => return Ok(Some(event)),
        }
        Ok(None)
    }
    /// The look goes on to another file, or ends: whole pictures again, and nothing is kept.
    pub(super) fn set_down(&mut self, motion: Motion) -> Result<()> {
        if self.lift.used() {
            let picture = 100 + self.choice.unwrap_or(0);
            if self.host.layer(picture).is_ok() {
                self.host
                    .ease(picture, "Opacity", 1., 150., Curve::Out, motion)?;
            }
            self.lift = lift::Lift::default();
        }
        Ok(())
    }
    /// The text in the look goes on to there.
    pub(super) fn read_on(&mut self, to: text::Go, motion: Motion) -> Result<()> {
        if let Some(r) = &self.reader {
            r.go(&mut self.input, to, self.host.scale(), motion)?;
        }
        Ok(())
    }
    /// The reader fits the file looked at, or there is none. True: the card changes with it.
    pub(super) fn thread_text(&mut self, ui: &Ui) -> Result<bool> {
        let path = (self.look && self.menu.is_none())
            .then(|| self.files.get(self.offset + self.choice?))
            .flatten()
            .map(|f| &f.path)
            .filter(|p| plays(p).is_none() && text::reads(p));
        let mut changed = false;
        if self.reader.as_ref().map(text::Reader::file) != path.map(PathBuf::as_path) {
            self.reader = path.map(|p| text::Reader::new(ui, p, READ)).transpose()?;
            self.input.viewport(&self.host, 0, None)?;
            changed = true;
        }
        if let Some(r) = &mut self.reader {
            changed |= r.poll(&mut self.input, self.host.scale())?;
        }
        Ok(changed)
    }
    fn toggle(&mut self) {
        if let Some(r) = &mut self.reel {
            r.toggle()
        }
    }
    /// The scrubber goes to the pointer.
    fn scrub(&mut self, done: bool) -> Result<()> {
        let (Some(r), Some(bar)) = (&mut self.reel, self.bar) else {
            return Ok(());
        };
        if !r.now.ready || r.now.length <= 0. {
            return Ok(());
        }
        let x = self.input.position()[0] - bar[0] as f32;
        let part = (x / bar[2] as f32).clamp(0., 1.);
        if !done {
            r.drag = Some(part);
            self.host.fill_track(FILL, part)?;
            if r.sought.is_some_and(|t| t.elapsed() < SCRUB) {
                return Ok(());
            }
        }
        r.seek(part);
        if done {
            r.drag = None
        }
        Ok(())
    }
    /// The file before or after, on another page of the stack too.
    fn step(&mut self, ui: &Ui, forward: bool, motion: Motion) -> Result<bool> {
        let at = self.offset + self.choice.unwrap_or(0);
        let next = if forward { at + 1 } else { at.wrapping_sub(1) };
        if next >= self.files.len() {
            return Ok(false);
        }
        self.slide = if forward { 1. } else { -1. };
        // The card on show learns which way it leaves.
        wear(self.tone);
        let (frame, _) = self.frame(ui)?;
        self.host.animate_tree(frame, motion)?;
        self.set_down(motion)?;
        // The old file is silent before the next one is even looked at.
        self.reel = None;
        if next / PAGE != at / PAGE {
            self.turn(forward);
        }
        self.choice = Some(next % PAGE);
        Ok(true)
    }
    /// The player fits the file looked at, or there is none. True: the card changes with it.
    pub(super) fn thread_reel(&mut self, dark: bool) -> bool {
        let path = (self.look && self.menu.is_none())
            .then(|| self.files.get(self.offset + self.choice?))
            .flatten()
            .map(|f| &f.path);
        // (a ".ts" that turned out to be no program)
        let film = |p: &PathBuf| {
            let read = self.reader.as_ref().filter(|r| r.file() == p);
            read.is_some_and(text::Reader::film).then_some(true)
        };
        let want = path.and_then(|p| Some((p, plays(p).or_else(|| film(p))?)));
        let mut changed = false;
        if self.reel.as_ref().map(|r| &r.path) != want.map(|w| w.0) {
            // (first the old one's end, then the new one's start)
            self.reel = None;
            self.reel = want.map(|(p, video)| Reel::new(p, video, self.start));
            changed = true;
        }
        if let Some(r) = &mut self.reel {
            r.rest(dark);
            changed |= r.poll();
        }
        changed
    }
    /// After the card is drawn: the picture into its layer, the bar and the time on their way.
    /// How long nothing more is due.
    pub(super) fn roll(&mut self, ui: &Ui, motion: Motion) -> Result<Duration> {
        let Some(r) = &mut self.reel else {
            return Ok(IDLE);
        };
        if let Ok(layer) = self.host.layer(VIDEO + self.choice.unwrap_or(0)) {
            r.player.show(layer);
        }
        if r.now.failed {
            return Ok(IDLE);
        }
        let words = r.words();
        if words != r.time {
            wear(self.tone);
            self.host.replace(TIME, time(ui, &words)?)?;
            r.time = words;
            // (without glides the bar takes each second as a step)
            r.stale |= motion.instant;
        }
        if r.drag.is_none() && std::mem::take(&mut r.stale) {
            let speed = if r.now.playing && r.now.ready && r.now.length > 0. {
                1. / r.now.length as f32
            } else {
                0.
            };
            self.host.fill_seek(FILL, r.part(), speed, motion)?;
        }
        Ok(r.wait())
    }
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        /// What the players of this test were told, and what they answer.
        static TOLD: RefCell<Vec<&'static str>> = const { RefCell::new(vec![]) };
        static STATE: RefCell<Now> = RefCell::new(Now::default());
    }
    struct Fake;
    fn tell(what: &'static str) {
        TOLD.with_borrow_mut(|t| t.push(what))
    }
    fn told() -> Vec<&'static str> {
        TOLD.take()
    }
    fn state(change: impl FnOnce(&mut Now)) {
        STATE.with_borrow_mut(change)
    }
    pub(in super::super) fn fake(_: &Path, _: bool) -> Box<dyn Player> {
        tell("open");
        STATE.take();
        Box::new(Fake)
    }
    impl Player for Fake {
        fn now(&self) -> Now {
            STATE.with_borrow(|s| *s)
        }
        fn play(&self) {
            tell("play");
            state(|s| s.playing = true)
        }
        fn pause(&self) {
            tell("pause");
            state(|s| s.playing = false)
        }
        fn seek(&self, to: f64) {
            tell("seek");
            state(|s| s.at = to)
        }
        fn show(&self, _: &Layer) {}
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            tell("free")
        }
    }
    fn still() -> Motion {
        Motion::resolve(Preset::Default, "layout", |_| None, false, false, false)
    }
    /// A hidden stack of these files, the first one chosen.
    fn stack<'a>(ui: &'a Ui, names: &[&str]) -> Result<Panel<'a>> {
        let mut p = test_panel(ui, names.len())?;
        for (f, name) in p.files.iter_mut().zip(names) {
            f.path = name.into();
        }
        p.rekey();
        p.choice = Some(0);
        told();
        Ok(p)
    }
    fn opened(length: f64, size: [u32; 2]) {
        state(|s| (s.ready, s.length, s.size) = (true, length, size))
    }
    fn space() -> Option<Event> {
        Some(Event::Character(32))
    }

    /// When the file itself next needs the Dock.
    fn due(p: &Panel) -> Duration {
        p.reel.as_ref().map_or(IDLE, Reel::wait)
    }

    #[test]
    fn a_name_says_what_plays() {
        for (name, kind) in [
            ("a.mp4", Some(true)),
            ("A.MKV", Some(true)),
            ("a.MOV", Some(true)),
            ("a.mp3", Some(false)),
            ("a.b.flac", Some(false)),
            // (a program's source as often as a video)
            ("a.ts", None),
            ("mp4", None),
            ("a.pdf", None),
        ] {
            assert_eq!(plays(Path::new(name)), kind, "{name}");
        }
        assert_eq!(
            (clock(5.9), clock(754.), clock(3671.)),
            ("0:05".into(), "12:34".into(), "1:01:11".into())
        );
        assert_eq!(fit([1080, 1920], STAGE), [202, 360]);
        assert_eq!(fit([1920, 1080], STAGE), STAGE);
    }
    #[test]
    fn a_look_plays_pauses_steps_and_frees() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = stack(&ui, &["a.mp4", "b.txt", "c.mp3"])?;
        p.event(&ui, None, m)?;
        assert!(told().is_empty(), "a stack plays nothing");
        p.event(&ui, space(), m)?;
        assert!(p.look);
        assert_eq!(told(), ["open", "play"]);
        // Nothing wakes the Dock until the file is there; then once a second.
        p.event(&ui, None, m)?;
        assert_eq!(due(&p), IDLE);
        opened(90., [1920, 1080]);
        state(|s| s.at = 3.25);
        p.event(&ui, None, m)?;
        let wait = due(&p);
        assert!((0.7..0.8).contains(&wait.as_secs_f32()), "{wait:?}");
        assert!(p.host.layer(VIDEO).is_ok() && p.host.layer(FILL).is_ok());
        assert_eq!(p.reel.as_ref().ok_or("reel")?.time, "0:03 / 1:30");
        // Space, a click on the picture and the button all pause and play.
        for (event, what) in [
            (Event::Character(32), "pause"),
            (Event::Activate(10), "play"),
            (Event::Activate(PLAY), "pause"),
        ] {
            p.event(&ui, Some(event), m)?;
            assert!(p.look);
            assert_eq!(told(), [what]);
            assert_eq!(due(&p) == IDLE, what == "pause", "paused is at rest");
        }
        // The old one is gone before the next is looked at; a text plays nothing.
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        assert_eq!((told(), p.choice, p.look), (vec!["free"], Some(1), true));
        assert!(p.reel.is_none() && p.host.layer(PLAY).is_err());
        p.event(&ui, Some(Event::Activate(ON)), m)?;
        assert_eq!((told(), p.choice), (vec!["open", "play"], Some(2)));
        p.event(&ui, Some(Event::Focus(BACK)), m)?;
        assert_eq!((told(), p.choice), (vec!["free"], Some(1)));
        // Space on it closes the look, as ever.
        p.event(&ui, space(), m)?;
        assert!(!p.look && told().is_empty());
        // Escape ends the sound with the look; so does the end of the stack itself, which is
        // also what a game or a hidden Dock does to it.
        p.choice = Some(0);
        p.event(&ui, space(), m)?;
        p.event(&ui, Some(Event::Close), m)?;
        assert_eq!((told(), p.look), (vec!["open", "play", "free"], false));
        p.event(&ui, space(), m)?;
        let mut pop = Popups {
            panel: Some(p),
            ..Default::default()
        };
        told();
        pop.close_panel(m);
        assert_eq!(told(), ["free"]);
        let mut p = stack(&ui, &["a.mp3"])?;
        p.event(&ui, space(), m)?;
        pop.panel = Some(p);
        drop(pop);
        assert_eq!(told(), ["open", "play", "free"]);
        Ok(())
    }
    #[test]
    fn a_file_windows_cannot_play_says_so() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = stack(&ui, &["a.mkv"])?;
        p.event(&ui, space(), m)?;
        state(|s| (s.failed, s.playing) = (true, false));
        p.event(&ui, None, m)?;
        assert_eq!(due(&p), IDLE);
        assert!(p.host.layer(SORRY).is_ok() && p.host.layer(PAPER).is_ok());
        assert!(p.host.layer(PLAY).is_err() && p.host.layer(VIDEO).is_err());
        p.event(&ui, space(), m)?;
        assert!(!p.look && told().last() == Some(&"free"));
        Ok(())
    }
    #[test]
    fn a_video_with_no_decoder_says_so() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut p = stack(&ui, &["one.mov"])?;
        p.event(&ui, space(), still())?;
        opened(30., [0, 0]);
        state(|s| s.at = 1.);
        told();
        p.event(&ui, None, still())?;
        let r = p.reel.as_ref().expect("reel");
        assert!(r.now.failed && !r.now.playing);
        assert_eq!(told(), ["pause"]);
        Ok(())
    }
    #[test]
    fn a_dark_screen_pauses() {
        let mut r = Reel::new(Path::new("a.mp3"), false, fake);
        r.rest(false);
        assert_eq!(told(), ["open", "play"]);
        r.poll();
        r.rest(true);
        r.poll();
        r.rest(true);
        assert_eq!(told(), ["pause"], "once");
    }
    #[test]
    fn the_scrubber_follows_the_pointer_and_lands_where_it_is_let_go() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = stack(&ui, &["a.mp3"])?;
        p.event(&ui, space(), m)?;
        // Not there yet: nothing to seek in.
        p.event(&ui, Some(Event::Press(SEEK)), m)?;
        opened(100., [0, 0]);
        p.event(&ui, None, m)?;
        told();
        // (the pointer of a hidden test is at 0,0: left of the bar)
        state(|s| s.at = 50.);
        for event in [Event::Press(SEEK), Event::Drag(SEEK, 9, 0)] {
            p.event(&ui, Some(event), m)?;
            assert_eq!(p.reel.as_ref().ok_or("reel")?.drag, Some(0.));
        }
        assert_eq!(told(), ["seek"], "a drag does not flood the player");
        p.event(&ui, Some(Event::Release(SEEK)), m)?;
        let r = p.reel.as_ref().ok_or("reel")?;
        assert!(r.drag.is_none() && r.now.at == 0. && p.look);
        assert_eq!(told(), ["seek"], "the last place always comes");
        Ok(())
    }
    #[test]
    fn steps_cross_pages_and_stop_at_the_ends() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = test_panel(&ui, 14)?;
        p.choice = Some(11);
        p.event(&ui, space(), m)?;
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        assert_eq!((p.offset, p.choice, p.look), (12, Some(0), true));
        for _ in 0..3 {
            p.event(&ui, Some(Event::Focus(ON)), m)?;
        }
        assert_eq!((p.offset, p.choice, p.look), (12, Some(1), true));
        assert!(p.host.layer(RIGHT).is_err() && p.host.layer(LEFT).is_ok());
        for _ in 0..2 {
            p.event(&ui, Some(Event::Focus(BACK)), m)?;
        }
        assert_eq!((p.offset, p.choice), (0, Some(11)));
        // The arrows count from the file after every step.
        assert_eq!(p.keys, keys(11));
        // Back in the stack its own buttons turn its pages again.
        p.event(&ui, Some(Event::Close), m)?;
        assert!(!p.look && p.keys.contains(&FOOTER));
        Ok(())
    }
    /// The window has room for a video, and the stack still stands where it stood without it.
    #[test]
    fn a_new_download_does_not_stop_the_film() -> Result<()> {
        let ui = Ui::new_proof()?;
        let names: Vec<_> = (0..13).map(|i| format!("{i}.mp4")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut p = stack(&ui, &names)?;
        p.choice = Some(11);
        p.event(&ui, space(), still())?;
        let list = std::iter::once("new.mp4")
            .chain(names.iter().copied())
            .map(|n| super::super::Entry {
                path: n.into(),
                image: None,
            })
            .collect();
        told();
        assert!(p.refresh(list));
        assert!(p.look && told().is_empty());
        assert_eq!((p.offset, p.choice), (PAGE, Some(0)));
        Ok(())
    }
    #[test]
    fn the_stack_stands_where_it_would_alone() {
        let d = preview::display();
        let (s, wide) = (d.percent as f32 / 100., d.pixels);
        let deep = preview::screen_height() as i32;
        for (edge, target) in [
            (Edge::Bottom, [wide / 2, deep - 150, 96, 96]),
            (Edge::Bottom, [wide - 120, deep - 150, 96, 96]),
            (Edge::Bottom, [20, deep - 150, 96, 96]),
            (Edge::Left, [20, deep / 2, 96, 96]),
            (Edge::Right, [wide - 120, deep / 2, 96, 96]),
        ] {
            let at = |room: [u32; 2]| {
                popup_origin(room.map(|v| (v as f32 * s).round() as i32), target, edge)
            };
            let (own, big, inset) = (at(ROOM), at(BIG), inset(target, edge, s));
            for i in 0..2 {
                let off = own[i] - big[i] - (inset[i] as f32 * s) as i32;
                assert!(off.abs() <= s.ceil() as i32, "{off}");
            }
        }
    }
    #[test]
    fn a_text_opens_scrolls_steps_and_goes() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let code: String = (1..=300)
            .map(|n| {
                format!("// line {n}\nlet a{n} = \"glass\"; // {n}\nfn b{n}() -> u32 {{ {n} }}\n")
            })
            .collect();
        let mut film = vec![0u8; 400];
        (film[0], film[188]) = (0x47, 0x47);
        let files = [
            ("one.rs", code.as_bytes()),
            ("two.txt", b"A short note.".as_slice()),
            ("three.unknown", b"\0\0\0"),
            ("four.ts", &film),
        ]
        .map(|(name, text)| text::tests::Temp::new(name, text));
        let names = files.each_ref().map(|f| f.0.to_str().unwrap_or_default());
        let mut p = stack(&ui, &names)?;
        p.event(&ui, None, m)?;
        assert!(p.reader.is_none(), "a stack reads nothing");
        // The card has the text's size at once; the words come when they are read.
        p.event(&ui, space(), m)?;
        let (key, size) = (text(0), p.card);
        assert!(p.look && size[2] == BIG[0] && p.host.layer(key).is_err());
        let read = |p: &mut Panel| -> Result<()> {
            let start = Instant::now();
            while !p.reader.as_ref().ok_or("a reader")?.answered() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
                p.event(&ui, None, m)?;
            }
            Ok(())
        };
        read(&mut p)?;
        assert!(p.reader.as_ref().is_some_and(text::Reader::ready));
        assert!(p.host.layer(key).is_ok() && p.host.layer(FACTS).is_ok());
        assert_eq!(p.card, size, "nothing jumps when the words come");
        let settle = |p: &mut Panel| -> Result<()> {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(400) {
                Input::pump(&mut [])?;
                p.event(&ui, None, m)?;
                Input::wait(&p.host, Duration::from_millis(10))?;
            }
            Ok(())
        };
        let place = |p: &mut Panel| -> Result<f32> {
            Ok(p.input.scroller().ok_or("a scroller")?.position()?)
        };
        for (to, moved) in [
            (text::Go::End(true), true),
            (text::Go::End(false), false),
            (text::Go::Lines(3), true),
        ] {
            p.go = Some(to);
            settle(&mut p)?;
            assert_eq!(place(&mut p)? > 0., moved, "{to:?}");
        }
        let at = place(&mut p)?;
        p.event(&ui, Some(Event::Wheel(text::Reader::target(key), -120)), m)?;
        settle(&mut p)?;
        assert!(place(&mut p)? > at && p.look && p.choice == Some(0));
        // The next file starts at its top; one that is no text keeps its page icon.
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        read(&mut p)?;
        assert!(p.choice == Some(1) && p.host.layer(key).is_err());
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        read(&mut p)?;
        assert!(p.host.layer(text(2)).is_err() && p.card[2] == STILL[0]);
        assert!(p.input.scroller().is_none());
        // A film that calls itself ".ts" plays.
        told();
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        read(&mut p)?;
        assert_eq!(told(), ["open", "play"]);
        // A click on the words closes the look, as on a picture, and nothing of them stays.
        p.choice = Some(0);
        p.event(&ui, None, m)?;
        read(&mut p)?;
        let words = text::Reader::target(key);
        p.event(&ui, Some(Event::Press(words)), m)?;
        assert!(p.down.is_some_and(|d| d.0 == 10));
        p.event(&ui, Some(Event::Activate(words)), m)?;
        assert!(!p.look && p.reader.is_none() && p.input.scroller().is_none());
        Ok(())
    }
    /// The text's card in both looks of the glass. Set DOCK_LOOK_PROOF to a folder to keep them.
    #[test]
    fn a_text_card_fits_its_window() -> Result<()> {
        let ui = Ui::new_proof()?;
        let code = include_str!("text.rs");
        let file = text::tests::Temp::new("sample.rs", code.as_bytes());
        let mut r = text::Reader::new(&ui, &file.0, READ)?;
        r.wait_for();
        let entry = Entry {
            path: file.0.clone(),
            image: None,
        };
        for (tone, name) in [(Tone::Dark, "dark"), (Tone::Light, "light")] {
            for total in [1, 30] {
                wear(tone);
                let head = Head {
                    total,
                    ..Head::default()
                };
                let show = Show {
                    text: Some(&r),
                    ..Show::default()
                };
                let tree = card(&ui, (1, &entry), &head, show, 0., 0)?;
                let (w, h) = tree.size();
                assert!(w <= BIG[0] && h <= BIG[1], "{w} {h}");
                if let Some(dir) = std::env::var_os("DOCK_LOOK_PROOF") {
                    let path = PathBuf::from(dir).join(format!("text-{name}-{total}.png"));
                    let dots = ui.offscreen(&tree, 200)?;
                    glass_ui::diagnostics::png(&path, 2 * w, 2 * h, dots)?;
                }
            }
        }
        wear(Tone::Dark);
        Ok(())
    }
    #[test]
    fn a_hold_lifts_and_the_rest_acts_as_before() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = stack(&ui, &["a.png", "b.png"])?;
        for f in &mut p.files {
            f.image = Some(lift::tests::disc(256, 192));
        }
        p.event(&ui, space(), m)?;
        assert!(p.look && p.spot.is_some());
        // (the pointer of a hidden test is at 0,0: beside the picture)
        let click = [Event::Press(10), Event::Activate(10)];
        let hold = |p: &mut Panel, found| -> Result<()> {
            p.event(&ui, Some(Event::Press(10)), m)?;
            p.lift.pressed();
            p.lift.held();
            p.lift.told(found);
            p.down = p.down.map(|(id, at)| (id, at - HOLD));
            p.event(&ui, None, m).map(drop)
        };
        hold(&mut p, true)?;
        assert!(p.lift.up() && p.look);
        // Let go: it stays up, and so does the look; "Copy" stands where the name was.
        p.event(&ui, Some(Event::Activate(10)), m)?;
        assert!(p.lift.up() && p.look);
        assert!(p.host.layer(COPY).is_ok() && p.host.layer(NAME).is_err());
        assert!(p.host.layer(lifted(0)).is_ok());
        // A click beside it only lets it sink; so does Escape, and the next one closes the look.
        for e in click {
            p.event(&ui, Some(e), m)?;
        }
        assert!(!p.lift.up() && p.look);
        hold(&mut p, true)?;
        p.event(&ui, Some(Event::Release(10)), m)?;
        p.event(&ui, Some(Event::Close), m)?;
        assert!(!p.lift.up() && p.look);
        p.event(&ui, Some(Event::Close), m)?;
        assert!(!p.look && !p.lift.used());
        // No subject: said in place of the name. The next file starts clean.
        p.event(&ui, space(), m)?;
        hold(&mut p, false)?;
        assert!(p.host.layer(SAID).is_ok() && !p.lift.up());
        p.event(&ui, Some(Event::Release(10)), m)?;
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        assert!(!p.lift.used() && p.host.layer(SAID).is_err());
        // A quick click closes, as ever.
        for e in [Event::Press(11), Event::Activate(11)] {
            p.event(&ui, Some(e), m)?;
        }
        assert!(!p.look);
        Ok(())
    }
    /// The lit edge is as wide on every side of a picture or a page icon, and neither has moved
    /// for the shadow round it.
    #[test]
    fn the_sheet_lies_evenly_round_its_picture() -> Result<()> {
        let ui = Ui::new_proof()?;
        let edge = glass_ui::SHADOW_REACH + 6;
        for (image, kind) in [
            (Some(lift::tests::disc(256, 192)), PLACE),
            (Some(lift::tests::disc(100, 400)), PLACE),
            (None, PAPER),
        ] {
            let file = Entry {
                path: r"C:\none\a.png".into(),
                image,
            };
            for total in [1, 30] {
                let head = Head {
                    total,
                    ..Head::default()
                };
                let tree = card(&ui, (1, &file), &head, Show::default(), 0., 0)?;
                let [x, y, w, h] = tree.rect_of(kind + 1).ok_or("the picture")?;
                let top = if total > 1 { TOP } else { 0 };
                let (ix, iy) = ((300 - (w + 12)) / 2, (268 - (h + 16)) / 2);
                assert_eq!([x, y], [20 + ix + 6, top + 10 + iy + 6]);
                assert_eq!(
                    tree.rect_of(SHEET + 1),
                    Some([
                        x - edge,
                        y - edge,
                        w + 2 * edge,
                        h + 2 * edge + glass_ui::SHADOW_DROP
                    ])
                );
            }
        }
        Ok(())
    }
    /// The large picture is for the file looked at only.
    #[test]
    fn a_large_picture_goes_with_its_look() -> Result<()> {
        let (ui, m) = (Ui::new_proof()?, still());
        let mut p = stack(&ui, &[r"C:\none\a.png", r"C:\none\b.png"])?;
        let small = lift::tests::disc(64, 48);
        for f in &mut p.files {
            f.image = Some(small.clone());
        }
        let width = |p: &Panel, i: usize| p.files[i].image.as_ref().map(|i| i.width);
        p.event(&ui, space(), m)?;
        let (tell, news) = mpsc::channel();
        p.larger = Some((p.files[0].path.clone(), news));
        tell.send(lift::tests::disc(256, 192))?;
        p.event(&ui, None, m)?;
        assert_eq!((width(&p, 0), p.look), (Some(256), true));
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        assert_eq!((width(&p, 0), width(&p, 1)), (Some(64), Some(64)));
        p.large = Some((p.files[1].path.clone(), Some(small.clone())));
        p.files[1].image = Some(lift::tests::disc(256, 192));
        assert_eq!(width(&p.small(), 1), Some(64), "nor for the next opening");
        Ok(())
    }
    /// The chosen picture grows out of its tile and goes back into it, whole in every frame. No
    /// other layer takes its place, and the arrows are not the stack's page buttons.
    #[test]
    fn a_picture_grows_out_of_its_tile_and_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
        let out = std::env::var_os("DOCK_LOOK_PROOF").map(PathBuf::from);
        let mut p = test_panel(&ui, 14)?;
        for (i, f) in p.files.iter_mut().enumerate() {
            let argb: u32 = if i == 5 { 0xffff0000 } else { 0xff00a000 };
            f.image = Some(Image {
                width: 256,
                height: 192,
                pixels: argb.to_le_bytes().repeat(256 * 192).into(),
            });
        }
        let mut eye = glass_ui::diagnostics::Observer::proof(&p.host)?;
        // The red picture's box, and how much of the window is the light under a chosen file.
        let mut watch = |p: &mut Panel, ms, name: &str| -> Result<Vec<([f32; 4], usize)>> {
            let (start, mut seen) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                p.event(&ui, None, m)?;
                let at = start.elapsed().as_millis();
                let path = out.as_ref().map(|d| d.join(format!("{name}-{at:03}.png")));
                eye.inspect_fading(path.as_deref(), |w, _, px| {
                    let (mut b, mut light) = ([u32::MAX, u32::MAX, 0, 0], 0);
                    for (n, v) in px.as_chunks::<4>().0.iter().enumerate() {
                        let (x, y) = (n as u32 % w, n as u32 / w);
                        if v[2] > 150 && v[1] < 60 && v[0] < 60 {
                            b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
                        }
                        light += usize::from(v[0] > v[2].saturating_add(60));
                    }
                    if b[2] > 0 {
                        seen.push((b.map(|v| v as f32), light));
                    }
                })?;
                glass_ui::flush_frame()?;
            }
            Ok(seen)
        };
        p.event(&ui, Some(Event::Focus(15)), m)?;
        let (tile, light) = *watch(&mut p, 500, "grid")?.last().ok_or("a tile")?;
        assert!(light > 0, "the chosen file is lit");
        let wide = |b: &[f32; 4]| b[2] - b[0];
        let whole = |all: &[([f32; 4], usize)]| {
            for (b, _) in all {
                let shape = wide(b) / (b[3] - b[1]);
                assert!((shape - 4. / 3.).abs() < 0.08, "cut: {all:?}");
            }
        };
        p.event(&ui, space(), m)?;
        assert!(p.host.layer(BACK).is_err() && p.host.layer(LEFT).is_ok());
        let up = watch(&mut p, 900, "up")?;
        let big = up.last().ok_or("a look")?.0;
        assert!(wide(&big) > 4. * wide(&tile), "{tile:?} {big:?}");
        whole(&up);
        assert!(up.is_sorted_by(|a, b| wide(&a.0) <= wide(&b.0) + 2.));
        let way = |all: &[([f32; 4], usize)]| {
            let on = |b: &[f32; 4]| wide(b) > wide(&tile) * 1.1 && wide(b) < wide(&big) * 0.95;
            all.iter().filter(|(b, _)| on(b)).count()
        };
        assert!(out.is_some() || way(&up) >= 3, "{up:?}");
        p.event(&ui, Some(Event::Close), m)?;
        assert!(p.host.layer(BACK).is_ok() && p.host.layer(LEFT).is_err());
        let down = watch(&mut p, 900, "down")?;
        whole(&down);
        assert!(down.is_sorted_by(|a, b| wide(&a.0) + 2. >= wide(&b.0)));
        assert!(out.is_some() || way(&down) >= 3, "{down:?}");
        let end = down.last().ok_or("a tile again")?;
        assert!(end.0.iter().zip(tile).all(|(a, b)| (a - b).abs() <= 1.));
        assert!(
            down.iter().all(|(_, blue)| *blue <= light + light / 10),
            "a blue block of more than {light}: {down:?}"
        );
        // Closed while it still grows: it turns round where it is.
        p.event(&ui, space(), m)?;
        let part = watch(&mut p, 80, "part")?;
        p.event(&ui, Some(Event::Close), m)?;
        let back = watch(&mut p, 900, "back")?;
        whole(&back);
        if let (Some((a, _)), Some((b, _))) = (part.last(), back.first()) {
            // (further on by a few frames of a busy PC, never the whole size at once)
            assert!(wide(b) < wide(&big) * 0.9 || wide(a) > wide(&big) * 0.7);
        }
        Ok(())
    }
    /// The next file slides in from the right and the old one leaves to the left, frame by frame.
    #[test]
    fn the_next_file_slides_in() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
        let out = std::env::var_os("DOCK_LOOK_PROOF").map(PathBuf::from);
        let mut p = stack(&ui, &["one.mp4", "two.mp4", "three.mp3", "four.txt"])?;
        let paint = |argb: u32| {
            let px = argb.to_le_bytes();
            Some(Image {
                width: 256,
                height: 144,
                pixels: px.repeat(256 * 144).into(),
            })
        };
        // Red, then blue.
        p.files[0].image = paint(0xffff0000);
        p.files[1].image = paint(0xff0000ff);
        p.files[2].image = paint(0xff00a000);
        let mut eye = glass_ui::diagnostics::Observer::proof(&p.host)?;
        // The middle of each colour across the window (physical pixels), frame by frame.
        let mut watch = |p: &mut Panel, ms, name: &str| -> Result<Vec<[Option<f32>; 2]>> {
            let (start, mut seen) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                p.event(&ui, None, m)?;
                let at = start.elapsed().as_millis();
                let path = out.as_ref().map(|d| d.join(format!("{name}-{at:03}.png")));
                eye.inspect_fading(path.as_deref(), |w, h, px| {
                    let row = &px[(h / 2 * w * 4) as usize..][..w as usize * 4];
                    let middle = |c: usize| {
                        let on = row.as_chunks::<4>().0.iter().enumerate();
                        let on = on.filter(|(_, v)| v[c] > 60 && v[c] / 2 > v[2 - c]);
                        let on: Vec<_> = on.map(|v| v.0).collect();
                        Some((on.first()? + on.last()?) as f32 / 2.)
                    };
                    seen.push([middle(2), middle(0)]);
                })?;
                glass_ui::flush_frame()?;
            }
            Ok(seen)
        };
        p.event(&ui, space(), m)?;
        opened(30., [1920, 1080]);
        let rest = watch(&mut p, 1200, "open")?.last().ok_or("frames")?[0].ok_or("red")?;
        p.event(&ui, Some(Event::Focus(ON)), m)?;
        opened(60., [1920, 1080]);
        let seen = watch(&mut p, 1000, "next")?;
        let old: Vec<_> = seen.iter().filter_map(|s| s[0]).collect();
        let new: Vec<_> = seen.iter().filter_map(|s| s[1]).collect();
        assert!(old.iter().any(|x| *x < rest - 4.), "left: {rest} {old:?}");
        assert!(old.iter().all(|x| *x < rest + 2.), "{rest} {old:?}");
        let way = new.iter().filter(|x| **x > rest + 2.).count();
        // (Two frames on the way prove a slide; a busy PC catches no more.)
        assert!(out.is_some() || way >= 2, "from the right: {rest} {new:?}");
        assert!(new.is_sorted_by(|a, b| a >= b), "{new:?}");
        assert!((new.last().ok_or("blue")? - rest).abs() < 2.);
        assert!(seen.last().ok_or("frames")?[0].is_none());
        for name in ["sound", "text"] {
            p.event(&ui, Some(Event::Focus(ON)), m)?;
            opened(200., [0, 0]);
            watch(&mut p, 500, name)?;
        }
        Ok(())
    }
}
