//! "Lift the subject": hold on a thing in a Quick Look picture and it rises off the picture,
//! ready to be copied or dragged out as a PNG with a clear background. The Dock's stacks and
//! Spotlight share it: the owner of the look tells it the presses, puts `layers` over its picture
//! and calls `drawn` after each tree.
use super::*;
use glass_sys::file_tools::{Item, Kind as FileKind, Why, lift};
use glass_ui::Transform;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// The lifted layers lie this much (DIP) over the picture on every side: room for the glow.
pub const MARGIN: u32 = 12;
/// The keys it uses from the one it is given: the box, what rises in it, the glow, the piece.
pub const KEYS: usize = 4;
const GROUP: usize = 1;
const GLOW: usize = 2;
const PIECE: usize = 3;
/// The keys of the piece in the hand, in its own window.
const AIR: usize = 10;
/// How far it rises, and how large it is up there.
const RISE: f32 = 6.;
const LARGE: f32 = 1.04;
/// What is left of the picture behind it.
const BEHIND: f32 = 0.55;
const SAID: Duration = Duration::from_secs(2);
/// Let go over an app: it sinks in there.
const LANDS: Appear = Appear {
    ms: 160.,
    scale: 0.8,
    ..Appear::EXIT
};

/// Whether a hold can lift something out of this file, by its name: one still picture.
pub fn lifts(file: &Path) -> bool {
    let gif = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    file.is_absolute() && !gif && Item::new(file, false).kind == FileKind::Picture
}
/// The file's picture as large as a look shows it. On a worker with COM.
pub(super) fn large(file: &Path) -> Option<Image> {
    (pilot_data::cached_preview(file))
        .or_else(|_| pilot_data::file_preview(file, 256))
        .ok()
}
struct Cut {
    mask: lift::Mask,
    piece: Image,
    glow: Image,
}
enum News {
    /// None: no clear subject.
    Cut(Option<Box<Cut>>),
    File(std::result::Result<PathBuf, Why>),
    Copied(bool),
}
#[derive(Default)]
enum Stage {
    #[default]
    Down,
    Up,
    /// On its way back into the picture.
    Sinking(Done),
}
type Drag = fn(&Path, &mut dyn FnMut()) -> bool;
pub struct Lift {
    /// One number per press: an older answer is dropped, and its worker stops.
    number: Arc<AtomicU32>,
    tell: mpsc::Sender<(u32, News)>,
    news: mpsc::Receiver<(u32, News)>,
    file: PathBuf,
    /// When the button went down on the picture, until it is let go.
    pressed: Option<Instant>,
    /// The hold has lasted: the answer counts, also after the button is up.
    asked: bool,
    answer: Option<Option<Box<Cut>>>,
    cut: Option<Box<Cut>>,
    stage: Stage,
    png: Option<PathBuf>,
    /// Some app took the PNG and may still be copying it: `sweep` removes it later.
    given: bool,
    /// "Copy" was asked for and is not done yet.
    copy: bool,
    copied: Option<bool>,
    said: Option<(&'static str, Instant)>,
    /// The hand pulls at the piece: how far (px).
    pull: Option<[f32; 2]>,
    /// What `drawn` still has to start.
    rises: bool,
    squash: bool,
    body: Option<Transform>,
    drag: Drag,
    clip: fn(&Path) -> bool,
}
impl Default for Lift {
    fn default() -> Self {
        let (tell, news) = mpsc::channel();
        Self {
            number: Arc::default(),
            tell,
            news,
            file: PathBuf::new(),
            pressed: None,
            asked: false,
            answer: None,
            cut: None,
            stage: Stage::Down,
            png: None,
            given: false,
            copy: false,
            copied: None,
            said: None,
            pull: None,
            rises: false,
            squash: false,
            body: None,
            drag: |png, moved| glass_sys::search::drag_copy(png, moved),
            clip: lift::copy,
        }
    }
}
impl Drop for Lift {
    fn drop(&mut self) {
        self.forget()
    }
}
/// The mask grown by 3 and softened, white, one pixel per DIP of the box round the picture.
fn glow(alpha: &[u8], [aw, ah]: [usize; 2], [w, h]: [u32; 2]) -> Image {
    let m = MARGIN as usize;
    let (w, h) = (w as usize, h as usize);
    let (gw, gh) = (w + 2 * m, h + 2 * m);
    let mut on = vec![0u32; gw * gh];
    for y in 0..h {
        for x in 0..w {
            on[(y + m) * gw + x + m] = u32::from(alpha[y * ah / h * aw + x * aw / w]);
        }
    }
    // Along the rows, then (turned) along the columns.
    let pass = |from: &[u32], w: usize, f: &dyn Fn(&[u32]) -> u32| -> Vec<u32> {
        let h = from.len() / w;
        let mut out = vec![0; from.len()];
        for (y, row) in from.chunks_exact(w).enumerate() {
            for x in 0..w {
                out[x * h + y] = f(&row[x.saturating_sub(3)..(x + 4).min(w)]);
            }
        }
        out
    };
    let grown = |v: &[u32]| v.iter().copied().max().unwrap_or(0);
    let soft = |v: &[u32]| v.iter().sum::<u32>() / 7;
    for f in [&grown as &dyn Fn(&[u32]) -> u32, &soft, &soft] {
        on = pass(&pass(&on, gw, f), gh, f);
    }
    Image {
        width: gw as u32,
        height: gh as u32,
        pixels: on.iter().flat_map(|a| [*a as u8; 4]).collect(),
    }
}
/// What is under `at` (parts 0..1) of a picture shown `shown` DIP large.
fn cut(image: &Image, at: [f32; 2], shown: [u32; 2]) -> Option<Box<Cut>> {
    let size = (image.width, image.height);
    let mask = lift::cut(&image.pixels, size, (at[0], at[1]))?;
    let alpha = mask.over(&image.pixels, size)?;
    let mut piece = image.pixels.to_vec();
    for (dot, a) in piece.as_chunks_mut::<4>().0.iter_mut().zip(&alpha) {
        *dot = dot.map(|c| (u32::from(c) * u32::from(*a) / 255) as u8);
    }
    Some(Box::new(Cut {
        glow: glow(&alpha, [size.0 as usize, size.1 as usize], shown),
        piece: Image {
            width: image.width,
            height: image.height,
            pixels: piece.into(),
        },
        mask,
    }))
}
impl Lift {
    /// Work for this press only, off the thread; what it says wakes the look.
    fn ask(&self, work: impl FnOnce(&mut dyn FnMut() -> bool) -> Option<News> + Send + 'static) {
        let mine = self.number.load(Ordering::Acquire);
        let (number, tell, wake) = (self.number.clone(), self.tell.clone(), preview::wake());
        glass_sys::named("dock-lift", move || {
            let mut newer = || number.load(Ordering::Acquire) != mine;
            let news = work(&mut newer);
            if newer() {
                if let Some(News::File(Ok(png))) = news {
                    lift::discard(&png);
                }
            } else if let Some(news) = news {
                let _ = tell.send((mine, news));
                wake()
            }
        });
    }
    /// A copy that is still being made ends without the look: this press keeps its number and its
    /// file until then, and the next one starts with new ones.
    fn part(&mut self) {
        if !std::mem::take(&mut self.copy) {
            return;
        }
        let (tell, news) = mpsc::channel();
        self.tell = tell;
        let news = std::mem::replace(&mut self.news, news);
        let mine = std::mem::take(&mut self.number).load(Ordering::Acquire);
        let (mut png, given, clip) = (self.png.take(), self.given, self.clip);
        glass_sys::named("dock-lift", move || {
            // (it ends when the last worker of this press is done)
            for (number, news) in news {
                match news {
                    News::File(Ok(made)) if number == mine => {
                        clip(&made);
                        png = Some(made);
                    }
                    News::File(Ok(old)) => lift::discard(&old),
                    _ => {}
                }
            }
            if let Some(png) = png.filter(|_| !given) {
                lift::discard(&png);
            }
        });
    }
    /// Everything of the last press goes, its temp file too when nobody took it.
    fn forget(&mut self) {
        self.part();
        self.number.fetch_add(1, Ordering::AcqRel);
        if let Some(png) = self.png.take().filter(|_| !self.given) {
            lift::discard(&png);
        }
        (self.pressed, self.pull, self.answer, self.cut) = (None, None, None, None);
        (self.asked, self.given, self.copied) = (false, false, None);
        (self.stage, self.body, self.rises) = (Stage::Down, None, false);
    }
    /// The button went down on the picture of `file`, `at` parts 0..1 of it, where it is `shown`
    /// (DIP) large. The cut starts before the hold is over, so most of it is done by then.
    pub fn press(&mut self, file: &Path, at: [f32; 2], shown: [u32; 2]) {
        self.forget();
        self.said = None;
        if !lifts(file) || !at.iter().all(|v| (0. ..=1.).contains(v)) {
            return;
        }
        self.file = file.into();
        self.pressed = Some(Instant::now());
        let file = self.file.clone();
        self.ask(move |newer| {
            if !lift::enabled() {
                return None;
            }
            let _com = status::Worker::new().ok()?;
            // A plain click is over after 150 ms and must not load the model; the picture
            // is read in that time, so a real hold does not wait for both.
            let began = Instant::now();
            let image = large(&file)?;
            std::thread::sleep(Duration::from_millis(150).saturating_sub(began.elapsed()));
            if newer() {
                return None;
            }
            Some(News::Cut(cut(&image, at, shown)))
        });
    }
    /// The button is up, or a quick drag took the whole file. True: this was a hold, no click.
    pub fn release(&mut self) -> bool {
        self.pull = None;
        self.pressed = None;
        if !self.asked {
            self.forget();
        }
        self.asked
    }
    /// There is something to put away before another picture takes this one's place.
    pub fn used(&self) -> bool {
        self.cut.is_some() || self.pressed.is_some() || self.said.is_some()
    }
    /// The piece is off the picture.
    pub fn up(&self) -> bool {
        matches!(self.stage, Stage::Up)
    }
    /// Whether the piece (as it lies in the picture, parts 0..1) is there.
    pub fn on_piece(&self, [x, y]: [f32; 2]) -> bool {
        let Some(mask) = self.cut.as_ref().filter(|_| self.up()).map(|c| &c.mask) else {
            return false;
        };
        let at = |v: f32, n: u32| (0. ..1.).contains(&v).then_some((v * n as f32) as usize);
        let place = at(y, mask.size.1).zip(at(x, mask.size.0));
        place.is_some_and(|(y, x)| mask.alpha[y * mask.size.0 as usize + x] > 127)
    }
    /// The button went down on the piece: a move from here drags it.
    pub fn grab(&mut self) {
        self.pressed = Some(Instant::now());
    }
    /// The hand moved this far (px) since the press. True: the move belongs to the piece, not to
    /// the whole file.
    pub fn pulled(&mut self, by: [f32; 2]) -> bool {
        let mine = self.pressed.is_some() && (self.up() || self.asked);
        if mine {
            self.pull = Some(by);
        }
        mine
    }
    /// The piece is pulled at and its file is there: call `carry`.
    pub fn ready(&self) -> bool {
        self.up() && self.pull.is_some() && self.png.is_some()
    }
    /// It sinks back into the picture. True: it was up.
    pub fn sink(&mut self, host: &mut Host, key: usize, picture: usize, m: Motion) -> Result<bool> {
        if !self.up() {
            return Ok(false);
        }
        let mut body = self.body.take();
        let done = host.batched(|h| {
            h.ease(key + GLOW, "Opacity", 0., 120., Curve::Leave, m)?;
            h.ease(picture, "Opacity", 1., 150., Curve::Out, m)?;
            match &mut body {
                Some(b) if !m.fade => b.target([0.; 2], [1.; 2], smooth(m)),
                _ => Ok(()),
            }
        })?;
        (self.body, self.stage, self.rises) = (body, Stage::Sinking(done), false);
        (self.pressed, self.pull) = (None, None);
        Ok(true)
    }
    /// "Copy": as soon as the full-size file is there.
    pub fn copy(&mut self) {
        if !self.copy && self.copied != Some(true) {
            (self.copy, self.copied) = (true, None);
            self.start_copy();
        }
    }
    fn start_copy(&self) {
        if let Some(png) = self.png.clone().filter(|_| self.copy) {
            let clip = self.clip;
            self.ask(move |_| Some(News::Copied(clip(&png))));
        }
    }
    /// Takes what is new. True: draw the look again (then call `drawn`).
    pub fn poll(&mut self, host: &mut Host, key: usize, picture: usize, m: Motion) -> Result<bool> {
        let mut changed = false;
        while let Ok((number, news)) = self.news.try_recv() {
            if number != self.number.load(Ordering::Acquire) {
                if let News::File(Ok(png)) = news {
                    lift::discard(&png);
                }
                continue;
            }
            match news {
                News::Cut(cut) => self.answer = Some(cut),
                News::File(Ok(png)) => {
                    self.png = Some(png);
                    self.start_copy();
                }
                News::File(Err(why)) => {
                    self.copy = false;
                    self.said = Some((why.line(), Instant::now()));
                    self.sink(host, key, picture, m)?;
                    changed = true;
                }
                News::Copied(done) => {
                    (self.copy, self.copied) = (false, Some(done));
                    changed = true;
                }
            }
        }
        self.asked |= self.pressed.is_some_and(|t| t.elapsed() >= HOLD);
        if self.asked
            && let Some(answer) = self.answer.take()
        {
            changed = true;
            if let Some(cut) = answer {
                let (file, mask) = (self.file.clone(), cut.mask.clone());
                if !cfg!(test) {
                    self.ask(move |newer| Some(News::File(lift::file(&file, &mask, newer))));
                }
                (self.cut, self.stage, self.rises) = (Some(cut), Stage::Up, true);
                self.said = None;
            } else {
                self.said = Some(("No clear subject here", Instant::now()));
                self.squash = true;
            }
        }
        if self.said.is_some_and(|(_, t)| t.elapsed() >= SAID) {
            self.said = None;
            changed = true;
        }
        if matches!(&self.stage, Stage::Sinking(done) if done.finished()) {
            self.forget();
            changed = true;
        }
        Ok(changed)
    }
    /// Until something is due on its own.
    pub fn wait(&self) -> Duration {
        let hold = (self.pressed.filter(|_| !self.asked && !self.up()))
            .map(|t| HOLD.saturating_sub(t.elapsed()));
        let said = self.said.map(|(_, t)| SAID.saturating_sub(t.elapsed()));
        let sinks = match &self.stage {
            Stage::Sinking(done) => Some(done.left()),
            _ => None,
        };
        [hold, said, sinks]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(IDLE)
    }
    /// The words that stand where the file's name is, for a moment.
    pub fn words(&self) -> Option<&'static str> {
        self.said.map(|s| s.0)
    }
    /// What the pill under the lifted piece says.
    pub fn pill(&self) -> Option<&'static str> {
        self.up().then_some(match self.copied {
            None if self.copy => "Copying\u{2026}",
            None => "Copy",
            Some(true) => "Copied",
            Some(false) => "Couldn't copy",
        })
    }
    /// The glow and the piece for a picture `w` by `h` DIP: it goes `MARGIN` further left and up
    /// than the picture, over it. None while nothing is lifted.
    pub fn layers(&self, [w, h]: [u32; 2], key: usize) -> Result<Option<Node>> {
        let Some(cut) = &self.cut else {
            return Ok(None);
        };
        let (bw, bh) = (w + 2 * MARGIN, h + 2 * MARGIN);
        let still = |n: Node, id: usize| {
            n.keyed(key + id)
                .entering(Appear::NONE)
                .leaving(Appear::NONE)
        };
        let picture = |i: &Image, w, h| {
            let (width, height, bgra) = (i.width, i.height, i.pixels.clone());
            Node::leaf(
                w,
                h,
                Paint::Image {
                    width,
                    height,
                    bgra,
                },
            )
        };
        let clear = || Node::leaf(bw, bh, Paint::Empty).map(Node::transparent);
        let group = clear()?.with_children(vec![
            (0, 0, still(picture(&cut.glow, bw, bh)?, GLOW)),
            (MARGIN, MARGIN, still(picture(&cut.piece, w, h)?, PIECE)),
        ])?;
        let holder = clear()?.with_children(vec![(0, 0, still(group, GROUP))])?;
        // (with its look, when that ends while it is up)
        Ok(Some(still(holder, 0).leaving(Appear::EXIT)))
    }
    /// After each tree with `layers` in it: starts what the last `poll` asked for. `picture` is
    /// the layer of the whole picture.
    pub fn drawn(&mut self, host: &mut Host, key: usize, picture: usize, m: Motion) -> Result<()> {
        if std::mem::take(&mut self.squash) {
            host.squash(picture, m)?;
        }
        if !self.up() {
            return Ok(());
        }
        if std::mem::take(&mut self.rises) {
            host.seed(key + GLOW, 1., 0.)?;
            host.ease(key + GLOW, "Opacity", 1., 150., Curve::Out, m)?;
            host.ease(picture, "Opacity", BEHIND, 150., Curve::Out, m)?;
            if !m.fade {
                self.body = Some(host.anchored(key + GROUP, [0.5; 2])?);
            }
            self.lean(host.scale(), Preset::Bouncy, m)?;
        }
        Ok(())
    }
    /// Where the piece hangs: up, and a little towards a hand that pulls at it.
    fn lean(&mut self, scale: f32, preset: Preset, m: Motion) -> Result<()> {
        let pull = self.pull.unwrap_or_default().map(|v| {
            let far = 14. * scale;
            far * (v * 0.25 / far).tanh()
        });
        if let Some(body) = &mut self.body {
            // (Energy Saver and battery keep their own calm spring)
            let preset = if m.live { preset } else { m.preset };
            let to = [pull[0], pull[1] - RISE * scale];
            body.target(to, [LARGE; 2], Motion { preset, ..m })?;
        }
        Ok(())
    }
    /// The hand moves and the file is not there yet: the piece leans after it.
    pub fn follow(&mut self, host: &Host, m: Motion) -> Result<()> {
        if self.up() {
            self.lean(host.scale(), Preset::Press, m)?;
        }
        Ok(())
    }
    /// The hand let go without a drag: the piece hangs straight again.
    pub fn rest(&mut self, host: &Host, m: Motion) -> Result<()> {
        if self.up() {
            self.lean(host.scale(), Preset::Smooth, m)?;
        }
        Ok(())
    }
    /// Drags the PNG out (this blocks until it is let go). `corner`: where `layers` lies on the
    /// screen (px). The piece follows the hand; dropped it sinks in there, called off it glides
    /// home and hangs over the picture again.
    pub fn carry(
        &mut self,
        ui: &Ui,
        host: &mut Host,
        (key, picture): (usize, usize),
        corner: [i32; 2],
        m: Motion,
    ) -> Result<()> {
        let Some(png) = self.png.clone().filter(|_| self.ready()) else {
            return Ok(());
        };
        let drag = self.drag;
        let mut air = if cfg!(test) {
            None
        } else {
            self.air(ui, host, corner, m)?
        };
        let mut lifted = false;
        let dropped = drag(&png, &mut || {
            // (what is only a picture never stops the drag)
            if let Some(air) = &mut air {
                if !std::mem::replace(&mut lifted, true) {
                    let _ = air.host.show_inactive();
                    let _ = host.ease(key + GROUP, "Opacity", 0., 0., Curve::Linear, m);
                }
                let _ = air.follow(Preset::Press, m);
            }
        });
        self.given |= dropped;
        (self.pressed, self.pull) = (None, None);
        if let Some(mut air) = air.filter(|_| lifted) {
            let done = if dropped {
                air.host
                    .batched(|h| h.transition(AIR + GROUP, LANDS, true, m))
                    .map_err(Into::into)
            } else {
                air.home(m)
            };
            if let Ok(done) = done {
                settle(&air.host, &done)?;
            }
        }
        if dropped {
            // Its place in the picture closes; the look stays for the next one.
            host.ease(picture, "Opacity", 1., 150., Curve::Out, m)?;
            let away = host.batched(|h| h.ease(key + GROUP, "Opacity", 0., 120., Curve::Leave, m));
            (self.body, self.stage) = (None, Stage::Sinking(away?));
        } else {
            host.ease(key + GROUP, "Opacity", 1., 0., Curve::Linear, m)?;
            self.rest(host, m)?;
        }
        Ok(())
    }
    fn air<'u>(
        &self,
        ui: &'u Ui,
        host: &Host,
        corner: [i32; 2],
        m: Motion,
    ) -> Result<Option<Air<'u>>> {
        let scale = host.scale();
        let Some(cut) = &self.cut else {
            return Ok(None);
        };
        // (the glow is one pixel per DIP)
        let shown = [cut.glow.width, cut.glow.height].map(|v| v - 2 * MARGIN);
        let Some(node) = self.layers(shown, AIR)? else {
            return Ok(None);
        };
        let [x, y, w, h] = glass_sys::search::screens();
        let room = [w, h].map(|v| (v as f32 / scale).ceil() as u32);
        let tree = Node::leaf(room[0], room[1], Paint::Empty)?
            .keyed(AIR + KEYS)
            .transparent()
            .with_children(vec![(0, 0, node)])?;
        // shortcut: with two screens of unlike scale the piece has one size on both; give each
        // its own window if that is ever seen.
        let mut over = ui.host(Kind::Overlay, &tree, 0, false)?;
        over.place([x, y], 0., 0)?;
        let mut body = over.anchored(AIR + GROUP, [0.5; 2])?;
        let home = [
            (corner[0] - x) as f32,
            (corner[1] - y) as f32 - RISE * scale,
        ];
        body.target(home, [LARGE; 2], Motion { instant: true, ..m })?;
        let hand = glass_sys::desktop::dock::cursor();
        Ok(Some(Air {
            grip: [0, 1].map(|i| home[i] - (hand[i] - [x, y][i]) as f32),
            corner: [x, y],
            home,
            body,
            host: over,
        }))
    }
}
fn smooth(m: Motion) -> Motion {
    Motion {
        preset: if m.live { Preset::Smooth } else { m.preset },
        ..m
    }
}
/// The piece in the hand, on a clear window over all screens that every click and drop goes
/// through.
struct Air<'u> {
    body: Transform,
    host: Host<'u>,
    corner: [i32; 2],
    /// Where it belongs in that window, and from the hand to it (px).
    home: [f32; 2],
    grip: [f32; 2],
}
impl Air<'_> {
    fn follow(&mut self, preset: Preset, m: Motion) -> Result<()> {
        let hand = glass_sys::desktop::dock::cursor();
        let to = [0, 1].map(|i| (hand[i] - self.corner[i]) as f32 + self.grip[i]);
        // Under the hand it moves also with Reduce motion: at once.
        let m = Motion {
            preset,
            instant: m.instant || m.fade,
            fade: false,
            ..m
        };
        Ok(self.body.target(to, [1.; 2], m)?)
    }
    fn home(&mut self, m: Motion) -> Result<Done> {
        let (body, home) = (&mut self.body, self.home);
        let m = Motion {
            instant: m.instant || m.fade,
            fade: false,
            ..smooth(m)
        };
        Ok(self.host.batched(|_| body.target(home, [LARGE; 2], m))?)
    }
}
/// The last bit of a drag's own animation (at most half a second).
fn settle(host: &Host, done: &Done) -> Result<()> {
    while !done.finished() {
        Input::pump(&mut [])?;
        Input::wait(host, done.left().min(Duration::from_millis(50)))?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const KEY: usize = 4000;
    const PICTURE: usize = 100;
    fn motion() -> Motion {
        Motion::resolve(Preset::Default, "layout", |_| None, true, false, false)
    }
    /// A red disc on a calm blue field.
    pub(in super::super) fn disc(w: u32, h: u32) -> Image {
        let pixels = (0..w * h).flat_map(|i| {
            let (x, y) = (
                (i % w) as f32 - w as f32 / 2.,
                (i / w) as f32 - h as f32 / 2.,
            );
            let shade = (i * 7919 % 13) as u8;
            if x.hypot(y) < h as f32 / 4. {
                [20, 30, 220 - shade, 255]
            } else {
                [200 - shade, 90, 30, 255]
            }
        });
        Image {
            width: w,
            height: h,
            pixels: pixels.collect::<Vec<_>>().into(),
        }
    }
    impl Lift {
        /// The worker's answer to the last press, without a worker or a file.
        pub(in super::super) fn told(&mut self, found: bool) {
            // (making the cut takes a debug build longer than a hold)
            let since = self.pressed.map(|t| t.elapsed());
            let made = found.then(|| cut(&disc(256, 192), [0.5; 2], [252, 189]).expect("a disc"));
            let number = self.number.load(Ordering::Acquire);
            let _ = self.tell.send((number, News::Cut(made)));
            self.pressed = since.map(|e| Instant::now() - e);
        }
        pub(in super::super) fn held(&mut self) {
            self.pressed = Some(Instant::now() - HOLD);
        }
        /// As `press`, without its worker.
        pub(in super::super) fn pressed(&mut self) {
            self.forget();
            self.pressed = Some(Instant::now());
        }
        fn saved(&mut self, file: std::result::Result<PathBuf, Why>) {
            let number = self.number.load(Ordering::Acquire);
            let _ = self.tell.send((number, News::File(file)));
        }
    }
    fn stage(ui: &Ui) -> Result<Host<'_>> {
        Ok(ui.host(Kind::Popup, &tree(&Lift::default())?, 100, false)?)
    }
    fn tree(lift: &Lift) -> Result<Node> {
        let picture = disc(256, 192);
        let picture = Node::leaf(
            252,
            189,
            Paint::Image {
                width: 256,
                height: 192,
                bgra: picture.pixels,
            },
        )?;
        let mut parts = vec![(40, 40, picture.keyed(PICTURE))];
        if let Some(layers) = lift.layers([252, 189], KEY)? {
            parts.push((40 - MARGIN, 40 - MARGIN, layers));
        }
        Ok(Node::leaf(340, 280, Paint::Empty)?
            .transparent()
            .keyed(1)
            .with_children(parts)?)
    }
    /// One pass of the look that owns it.
    fn pass(lift: &mut Lift, host: &mut Host, m: Motion) -> Result<()> {
        if lift.poll(host, KEY, PICTURE, m)? {
            host.animate_tree(tree(lift)?, m)?;
            lift.drawn(host, KEY, PICTURE, m)?;
        }
        Ok(())
    }

    #[test]
    fn only_still_pictures_lift() {
        for (name, yes) in [
            (r"C:\a\b.JPG", true),
            (r"C:\a\b.heic", true),
            (r"C:\a\b.gif", false),
            (r"C:\a\b.mp4", false),
            (r"C:\a\b.txt", false),
            ("b.png", false),
        ] {
            assert_eq!(lifts(Path::new(name)), yes, "{name}");
        }
    }
    #[test]
    fn the_piece_is_the_disc_and_its_glow_goes_round_it() {
        let cut = cut(&disc(256, 192), [0.5; 2], [252, 189]).expect("a disc");
        let at = |i: &Image, x: u32, y: u32| i.pixels[((y * i.width + x) * 4 + 3) as usize];
        assert_eq!(at(&cut.piece, 128, 96), 255);
        assert_eq!(at(&cut.piece, 10, 10), 0);
        // Premultiplied: no colour without cover.
        let dots = cut.piece.pixels.as_chunks::<4>().0;
        assert!(dots.iter().all(|d| d[..3].iter().all(|c| *c <= d[3])));
        assert_eq!((cut.glow.width, cut.glow.height), (276, 213));
        let middle = (138, 106);
        assert_eq!(at(&cut.glow, middle.0, middle.1), 255);
        let edge = middle.0 + 47;
        let beside = at(&cut.glow, edge + 4, middle.1);
        assert!((40..255).contains(&beside), "{beside}");
        assert_eq!(at(&cut.glow, edge + 20, middle.1), 0);
        // A subject cut off by the picture's edge glows past it, inside the box.
        let glow = glow(&[255; 16], [4, 4], [40, 40]);
        assert!(at(&glow, 9, 32) > 0 && at(&glow, 0, 32) == 0);
    }
    /// The whole way from a press on a real file to the piece, as in a look.
    #[test]
    fn a_press_on_a_picture_file_finds_the_disc() -> Result<()> {
        if !lift::enabled() {
            return Ok(());
        }
        let file = std::env::temp_dir().join(format!("dock-lift-{}.png", std::process::id()));
        let ui = Ui::new_proof()?;
        glass_ui::diagnostics::png(&file, 400, 300, disc(400, 300).pixels.to_vec())?;
        let mut host = stage(&ui)?;
        let mut l = Lift::default();
        l.press(&file, [0.5; 2], [252, 189]);
        let start = Instant::now();
        while !l.up() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
            pass(&mut l, &mut host, motion())?;
        }
        std::fs::remove_file(&file)?;
        assert!(l.on_piece([0.5, 0.5]) && !l.on_piece([0.1, 0.1]));
        Ok(())
    }
    #[test]
    fn a_click_and_an_old_answer_lift_nothing() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (mut host, m) = (stage(&ui)?, motion());
        let mut l = Lift::default();
        l.pressed();
        l.told(true);
        pass(&mut l, &mut host, m)?;
        assert!(!l.up() && l.wait() <= HOLD);
        assert!(!l.release(), "a click stays a click");
        // The answer to the press before arrives during the next one.
        l.pressed();
        let old = l.number.fetch_add(1, Ordering::AcqRel);
        let made = cut(&disc(256, 192), [0.5; 2], [252, 189]);
        l.tell.send((old, News::Cut(made)))?;
        l.held();
        pass(&mut l, &mut host, m)?;
        assert!(!l.up() && l.answer.is_none());
        // The answer that comes late still counts, also after the hand let go.
        assert!(l.release(), "a hold is no click");
        l.told(true);
        pass(&mut l, &mut host, m)?;
        assert!(l.up() && l.pill() == Some("Copy"));
        assert!(l.on_piece([0.5, 0.5]) && !l.on_piece([0.05, 0.05]) && !l.on_piece([1.5, 0.5]));
        Ok(())
    }
    #[test]
    fn no_subject_and_a_refusal_say_so_for_two_seconds() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (mut host, m) = (stage(&ui)?, motion());
        let mut l = Lift::default();
        l.pressed();
        l.held();
        l.told(false);
        pass(&mut l, &mut host, m)?;
        assert_eq!(l.words(), Some("No clear subject here"));
        assert!(!l.up() && l.wait() <= SAID);
        l.said = l.said.map(|s| (s.0, s.1 - SAID));
        pass(&mut l, &mut host, m)?;
        assert_eq!((l.words(), l.wait()), (None, IDLE));
        l.pressed();
        l.held();
        l.told(true);
        pass(&mut l, &mut host, m)?;
        assert!(l.up());
        l.saved(Err(Why::Off));
        pass(&mut l, &mut host, m)?;
        assert!(!l.up() && l.words() == Some(Why::Off.line()));
        Ok(())
    }
    #[test]
    fn a_drag_waits_for_the_file_and_only_a_drop_keeps_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (mut host, m) = (stage(&ui)?, motion());
        for dropped in [false, true] {
            let mut l = Lift::default();
            l.drag = if dropped {
                |_, moved| {
                    moved();
                    true
                }
            } else {
                |_, _| false
            };
            l.pressed();
            assert!(!l.pulled([9., 0.]), "a quick drag takes the whole file");
            l.held();
            l.told(true);
            pass(&mut l, &mut host, m)?;
            assert!(l.pulled([40., 0.]) && !l.ready());
            l.follow(&host, m)?;
            l.saved(Ok(PathBuf::from("a (cut-out).png")));
            pass(&mut l, &mut host, m)?;
            assert!(l.ready());
            l.carry(&ui, &mut host, (KEY, PICTURE), [0, 0], m)?;
            assert_eq!((l.given, l.up(), l.ready()), (dropped, !dropped, false));
        }
        Ok(())
    }
    /// "Copy" before the file is there: the pill says so, and the copy ends also when the look
    /// (or another press) puts the piece away first.
    #[test]
    fn a_copy_that_was_asked_for_ends_without_the_look() -> Result<()> {
        static CLIPS: AtomicU32 = AtomicU32::new(0);
        let clips = |want: u32| {
            let start = Instant::now();
            while CLIPS.load(Ordering::Acquire) < want && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(CLIPS.load(Ordering::Acquire), want);
        };
        let png = || News::File(Ok(PathBuf::from("a (cut-out).png")));
        let ui = Ui::new_proof()?;
        let (mut host, m) = (stage(&ui)?, motion());
        let up = |host: &mut Host| -> Result<Lift> {
            let mut l = Lift::default();
            l.clip = |_| {
                CLIPS.fetch_add(1, Ordering::AcqRel);
                true
            };
            l.pressed();
            l.held();
            l.told(true);
            pass(&mut l, host, m)?;
            assert_eq!(l.pill(), Some("Copy"));
            Ok(l)
        };
        // The look stays: one copy, however often it is clicked.
        let mut l = up(&mut host)?;
        l.copy();
        l.copy();
        assert_eq!(l.pill(), Some("Copying\u{2026}"));
        l.saved(Ok(PathBuf::from("a (cut-out).png")));
        pass(&mut l, &mut host, m)?;
        l.copy();
        clips(1);
        let start = Instant::now();
        while l.pill() != Some("Copied") && start.elapsed() < Duration::from_secs(5) {
            pass(&mut l, &mut host, m)?;
        }
        assert_eq!(l.pill(), Some("Copied"));
        drop(l);
        // The look closes while the file is still being made.
        let mut l = up(&mut host)?;
        l.copy();
        let late = (l.tell.clone(), l.number.clone());
        let mine = late.1.load(Ordering::Acquire);
        drop(l);
        assert_eq!(late.1.load(Ordering::Acquire), mine, "its worker goes on");
        late.0.send((mine, png()))?;
        drop(late);
        clips(2);
        // Another press: the same, and the new one starts clean.
        let mut l = up(&mut host)?;
        l.copy();
        let late = (l.tell.clone(), l.number.load(Ordering::Acquire));
        l.pressed();
        assert!(!l.copy && l.pill().is_none());
        late.0.send((late.1, png()))?;
        drop(late);
        clips(3);
        // Nobody asked for a copy: the worker is told to stop, and nothing is copied.
        let l = up(&mut host)?;
        let number = l.number.clone();
        let mine = number.load(Ordering::Acquire);
        drop(l);
        assert_ne!(number.load(Ordering::Acquire), mine);
        clips(3);
        Ok(())
    }
    /// Rise, stand still, sink: read back from the composed frames. Set DOCK_LIFT_PROOF to a
    /// folder to keep them as pictures.
    #[test]
    fn the_piece_rises_and_sinks_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let out = std::env::var_os("DOCK_LIFT_PROOF").map(PathBuf::from);
        for (name, m) in [
            ("full", motion()),
            (
                "reduced",
                Motion {
                    fade: true,
                    live: false,
                    ..motion()
                },
            ),
        ] {
            let mut host = stage(&ui)?;
            let mut eye = glass_ui::diagnostics::Observer::proof(&host)?;
            // The disc's top row, and how blue a corner of the picture is.
            let mut watch = |l: &mut Lift, host: &mut Host, step: &str| -> Result<Vec<(u32, u8)>> {
                let (start, mut seen) = (Instant::now(), vec![]);
                while start.elapsed() < Duration::from_millis(900) {
                    Input::pump(&mut [])?;
                    pass(l, host, m)?;
                    let at = start.elapsed().as_millis();
                    let path = (out.as_ref()).map(|d| d.join(format!("{name}-{step}-{at:03}.png")));
                    eye.inspect_fading(path.as_deref(), |w, h, px| {
                        let dot = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..4];
                        let top = (0..h).find(|y| {
                            dot(w * 166 / 340, *y)[2] > 190 && dot(w * 166 / 340, *y)[0] < 60
                        });
                        let corner = dot(w * 60 / 340, h * 60 / 280)[0];
                        seen.extend(top.map(|t| (t, corner)));
                    })?;
                    glass_ui::flush_frame()?;
                }
                Ok(seen)
            };
            let mut l = Lift::default();
            let flat = *watch(&mut l, &mut host, "rest")?
                .last()
                .ok_or("a picture")?;
            l.pressed();
            l.held();
            l.told(true);
            let up = watch(&mut l, &mut host, "up")?;
            let high = *up.last().ok_or("a piece")?;
            assert!(
                high.1 < flat.1 - 40,
                "the picture behind it: {flat:?} {high:?}"
            );
            if m.fade {
                // (its soft edge shows the paler picture)
                assert!(
                    high.0.abs_diff(flat.0) <= 2,
                    "no movement: {flat:?} {high:?}"
                );
            } else {
                assert!(high.0 < flat.0, "it rises: {flat:?} {high:?}");
            }
            // A redraw while it is up moves nothing.
            host.animate_tree(tree(&l)?, m)?;
            l.drawn(&mut host, KEY, PICTURE, m)?;
            let same = watch(&mut l, &mut host, "again")?;
            assert!(
                same.iter().all(|s| s.0 == high.0 && s.1 <= high.1 + 2),
                "{same:?}"
            );
            assert!(l.sink(&mut host, KEY, PICTURE, m)?);
            let down = watch(&mut l, &mut host, "down")?;
            assert_eq!(down.last().ok_or("a picture")?.0, flat.0);
            assert!(down.last().ok_or("a picture")?.1 + 3 > flat.1);
            assert!(host.layer(KEY).is_err(), "nothing is left over");
        }
        Ok(())
    }
}
