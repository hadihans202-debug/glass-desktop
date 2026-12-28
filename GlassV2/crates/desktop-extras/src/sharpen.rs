//! "Make sharper": the picture in one glass window with a line to drag, before on its left and
//! after on its right, at the copy's real pixels, then "Save".
//! `GlassV2.exe --sharpen <starter's process id>`, started by `glass_sys::file_tools::sharpen::open`.
//! Its own process, so all of the picture's memory goes when it closes.
use crate::cover::{CANCEL, LINE, Starter, game_in_front, nap, refusal, work};
use crate::{BLUE, Look, MARGIN, Parts, Result, center, fx, rect, text};
use glass_sys::file_tools::{
    Why,
    sharpen::{self, Original, Pair},
};
use glass_ui::{Curve, Event, Host, Input, Kind, Loop, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const PAD: u32 = 16;
const ROW: u32 = 32;
const RADIUS: f32 = 24.;
const MIN: u32 = 520;
const SEG_W: u32 = 104;
const SMALL_W: u32 = 76;
const SAVE_W: u32 = 140;
const KNOB_D: u32 = 32;

/// The window's own root; the sheet sits in its middle.
const WHOLE: usize = 5;
const CANVAS: usize = 11;
const BEFORE: usize = 13;
const AFTER: usize = 14;
const BEFORE_PIC: usize = 15;
const AFTER_PIC: usize = 16;
const DIVIDER: usize = 17;
const KNOB: usize = 18;
const BUSY: usize = 19;
const TWICE: usize = 20;
const SAME: usize = 24 + 10;
const PICK: usize = 38;
const SAVE: usize = 42;

/// One axis of the picture on the sheet, all in picture pixels.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Axis {
    picture: u32,
    view: u32,
    /// The first pixel in view.
    pan: u32,
    /// The piece that is cut out and mounted: larger than the view, so a drag moves it only.
    from: u32,
    len: u32,
}
impl Axis {
    /// `room` DIP on screen for a picture of `picture` pixels, one for one.
    fn new(picture: u32, room: u32, scale: f32) -> Self {
        let dip = ((picture as f32 / scale) as u32).clamp(1, room.max(1));
        let view = ((dip as f32 * scale).round() as u32).clamp(1, picture);
        let mut axis = Axis {
            picture,
            view,
            pan: (picture - view) / 2,
            from: 0,
            len: (view + view / 2).min(picture),
        };
        axis.cut();
        axis
    }
    fn cut(&mut self) {
        self.from = self
            .pan
            .saturating_sub(self.view / 4)
            .min(self.picture - self.len);
    }
    /// The view starts at `pan` now. True: the mounted piece no longer covers it well.
    fn drag(&mut self, pan: f32) -> bool {
        self.pan = pan.round().clamp(0., (self.picture - self.view) as f32) as u32;
        let (low, end) = (self.pan.saturating_sub(self.from), self.from + self.len);
        let near = self.view / 8;
        let out = self.pan < self.from || self.pan + self.view > end;
        let again = out
            || (low < near && self.from > 0)
            || (end - (self.pan + self.view) < near && end < self.picture);
        if again {
            self.cut();
        }
        again
    }
    /// How far the mounted piece sits left of (above) the view.
    fn shift(&self) -> f32 {
        self.from as f32 - self.pan as f32
    }
}

/// The piece `x` x `y` of a picture `width` pixels wide.
fn piece(dots: &[u8], width: u32, x: Axis, y: Axis) -> Arc<[u8]> {
    let mut out = Vec::with_capacity(x.len as usize * y.len as usize * 4);
    for row in y.from..y.from + y.len {
        let at = (row as usize * width as usize + x.from as usize) * 4;
        out.extend_from_slice(&dots[at..at + x.len as usize * 4]);
    }
    out.into()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Say {
    Working,
    Ready,
    Saving,
    Saved,
    Failed(Why),
}

struct View {
    size: (u32, u32),
    shrunk: bool,
    can_double: bool,
    twice: bool,
    scale: f32,
    /// Room on the sheet, DIP.
    room: (u32, u32),
    pair: Option<Arc<Pair>>,
    axes: [Axis; 2],
    /// Where the line is, 0..1 of the view.
    line: f32,
    say: Say,
    /// How far the model file is with the picture.
    percent: Option<usize>,
    /// The copy shown was made by the model file.
    modelled: bool,
}
impl View {
    fn new(size: (u32, u32), shrunk: bool, can_double: bool, room: (u32, u32), scale: f32) -> Self {
        let mut view = View {
            size,
            shrunk,
            can_double,
            twice: can_double,
            scale,
            room,
            pair: None,
            axes: Default::default(),
            line: 0.5,
            say: Say::Working,
            percent: None,
            modelled: false,
        };
        view.frame();
        view
    }
    /// The size of the copy.
    fn copy(&self) -> (u32, u32) {
        let times = if self.twice { 2 } else { 1 };
        (self.size.0 * times, self.size.1 * times)
    }
    fn frame(&mut self) {
        let (w, h) = self.copy();
        self.axes = [
            Axis::new(w, self.room.0, self.scale),
            Axis::new(h, self.room.1, self.scale),
        ];
    }
    fn dip(&self, px: u32) -> u32 {
        ((px as f32 / self.scale).round() as u32).max(1)
    }
    /// The view's size and place on the sheet (inside its margin), DIP.
    fn canvas(&self) -> [u32; 4] {
        let [w, h] = [self.dip(self.axes[0].view), self.dip(self.axes[1].view)];
        [(self.wide() - w) / 2, PAD, w, h]
    }
    fn wide(&self) -> u32 {
        (self.dip(self.axes[0].view) + 2 * PAD).max(MIN)
    }
    /// Where the line goes for a pointer `x` DIP into a window `whole` DIP wide.
    fn line_at(&self, x: f32, whole: u32) -> f32 {
        let [left, _, w, _] = self.canvas();
        let sheet = whole.saturating_sub(self.wide() + 2 * MARGIN) / 2;
        ((x - (sheet + MARGIN + left) as f32) / w as f32).clamp(0., 1.)
    }
    fn words(&self) -> String {
        if let (Say::Working, Some(done)) = (self.say, self.percent) {
            return format!("Working… {done}%");
        }
        match self.say {
            Say::Working => "Working…",
            Say::Saving => "Saving…",
            Say::Saved => "Saved beside the original",
            Say::Failed(why) => why.line(),
            Say::Ready if self.shrunk => "The copy gets 12 megapixels",
            Say::Ready if !self.can_double => "This picture is already large",
            Say::Ready if !self.twice => "Crisper. It adds no new detail.",
            Say::Ready if self.modelled => "Larger and crisper.",
            Say::Ready => "Larger and crisper. It adds no new detail.",
        }
        .into()
    }
    fn busy(&self) -> bool {
        matches!(self.say, Say::Working | Say::Saving | Say::Saved)
    }
    fn ready(&self) -> bool {
        self.pair.is_some() && !self.busy()
    }
    fn keys(&self) -> Vec<usize> {
        match self.say {
            Say::Saving | Say::Saved => vec![],
            Say::Working if self.can_double => vec![TWICE, SAME, CANCEL],
            Say::Working => vec![CANCEL],
            _ if self.can_double => vec![CANVAS, KNOB, TWICE, SAME, CANCEL, SAVE],
            _ => vec![CANVAS, KNOB, SAME, CANCEL, SAVE],
        }
    }
    fn tree(&self, ui: &Ui, look: Look) -> Result<Node> {
        let [x, y, w, h] = self.canvas();
        let mut inside = Vec::new();
        if let Some(pair) = &self.pair {
            // After lies under, before on top and clipped at the line.
            for (key, pic, dots) in [
                (AFTER, AFTER_PIC, &pair.after),
                (BEFORE, BEFORE_PIC, &pair.before),
            ] {
                let [ax, ay] = self.axes;
                let paint = Paint::Image {
                    width: ax.len,
                    height: ay.len,
                    bgra: piece(dots, pair.size.0, ax, ay),
                };
                let layer = Node::leaf(self.dip(ax.len), self.dip(ay.len), paint)?.keyed(pic);
                let layer = layer
                    .horizontal_viewport(w)?
                    .viewport(h)?
                    .keyed(key)
                    .transparent();
                inside.push((0, 0, layer));
            }
        }
        if self.say == Say::Working {
            let band = (w * 2 / 5).max(1);
            let light = rect(band, h, 0x38ffffff, 8.)?.keyed(BUSY);
            inside.push(((w - band) / 2, 0, light));
        }
        let canvas = rect(w, h, look.track(), 0.)?
            .continuous(false)
            .keyed(CANVAS)
            .accessible("Picture. Drag to look at another part", Role::List)
            .with_children(inside)?;
        let mut parts: Parts = vec![(x, y, canvas)];
        if self.pair.is_some() {
            parts.push((x + w / 2, y, rect(2, h, 0xffffffff, 1.)?.keyed(DIVIDER)));
            let knob = look
                .plate(KNOB_D, KNOB_D, KNOB_D as f32 / 2., KNOB)?
                .accessible("Before and after. Drag", Role::Button)
                .with_children(vec![center(
                    0,
                    0,
                    KNOB_D,
                    KNOB_D,
                    ui.symbol('\u{e8ab}', 14., look.ink())?,
                )])?;
            let ky = (y + h / 2).saturating_sub(KNOB_D / 2);
            parts.push((x + (w / 2).saturating_sub(KNOB_D / 2), ky, knob));
        }
        let mut at = y + h.max(KNOB_D) + 12;
        let wide = self.wide();
        let line = text(ui, &self.words(), 13., 500, wide - 2 * PAD, look.ink())?;
        parts.push(center(0, at, wide, 20, line.keyed(LINE)));
        at += 28;
        // The two sizes, with a plate that glides under the chosen one.
        let sizes: &[(usize, &str)] = if self.can_double {
            &[(TWICE, "2x larger"), (SAME, "Same size")]
        } else {
            &[(SAME, "Same size")]
        };
        let picked = if self.twice || !self.can_double { 0 } else { 1 };
        let plate = rect(SEG_W, ROW, look.tile(), ROW as f32 / 2.)?.keyed(PICK);
        parts.push((PAD + picked * SEG_W, at, plate));
        for (i, &(key, title)) in sizes.iter().enumerate() {
            let label = text(ui, title, 13., 500, SEG_W - 16, look.ink())?.keyed(key + 1);
            let part = rect(SEG_W, ROW, 0, ROW as f32 / 2.)?
                .keyed(key)
                .accessible(title, Role::Button)
                .with_children(vec![center(0, 0, SEG_W, ROW, label)])?;
            parts.push((PAD + i as u32 * SEG_W, at, part));
        }
        let save = if self.shrunk {
            "Save 12 MP copy"
        } else {
            "Save"
        };
        let mut right = wide - PAD;
        for (key, title, width) in [(SAVE, save, SAVE_W), (CANCEL, "Cancel", SMALL_W)] {
            right -= width;
            let on = self.keys().contains(&key);
            let (fill, ink) = match (key == SAVE, on) {
                (true, true) => (BLUE, 0xffffffff),
                (_, on) => (look.tile(), if on { look.ink() } else { look.muted() }),
            };
            let label = text(ui, title, 13., 500, width - 16, ink)?.keyed(key + 1);
            let button = rect(width, ROW, fill, ROW as f32 / 2.)?
                .keyed(key)
                .accessible(title, Role::Button)
                .with_children(vec![center(0, 0, width, ROW, label)])?;
            parts.push((right, at, button));
            right -= 8;
        }
        look.sheet(wide, at + ROW + PAD, RADIUS, parts)
    }
    /// Puts the two pictures, the line and the knob where the drags left them.
    fn settle(&self, host: &Host) -> Result<()> {
        if self.pair.is_none() {
            return Ok(());
        }
        let still = Motion {
            instant: true,
            fade: false,
            live: false,
            preset: Preset::Snappy,
            speed: 1.,
        };
        for key in [BEFORE_PIC, AFTER_PIC] {
            host.carry(key, [self.axes[0].shift(), self.axes[1].shift()])?;
        }
        host.clip_to(AFTER, 1., 0., Curve::Linear, still)?;
        host.clip_to(BEFORE, self.line, 0., Curve::Linear, still)?;
        let [_, _, w, _] = self.canvas();
        let x = (self.line - 0.5) * w as f32 * host.scale();
        for key in [DIVIDER, KNOB] {
            host.carry(key, [x, 0.])?;
        }
        Ok(())
    }
    /// The line sweeps once from 85 % to the middle, so he sees what it does.
    fn sweep(&self, host: &Host, motion: Motion) -> Result<()> {
        if motion.instant || motion.fade {
            return Ok(());
        }
        let [_, _, w, _] = self.canvas();
        for key in [DIVIDER, KNOB] {
            host.carry(key, [0.35 * w as f32 * host.scale(), 0.])?;
            let seconds = roll_seconds(motion.speed);
            host.roll(key, glass_ui::Axis::X, 0., seconds, Curve::Standard, 60)?;
        }
        host.clip_to(BEFORE, 0.85, 0., Curve::Standard, motion)?;
        host.clip_to(BEFORE, 0.5, SWEEP_MS, Curve::Standard, motion)?;
        Ok(())
    }
}
/// `sheet` in the middle of a window that keeps its first, largest size.
fn centred(sheet: Node, (w, h): (u32, u32)) -> Result<Node> {
    let (sw, sh) = sheet.size();
    let (x, y) = (w.saturating_sub(sw) / 2, h.saturating_sub(sh) / 2);
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(WHOLE)
        .transparent()
        .with_children(vec![(x, y, sheet)])?)
}
const SWEEP_MS: f32 = 500.;
/// `roll` follows the clock and `clip_to` the speed setting: the time that keeps them together.
fn roll_seconds(speed: f32) -> f32 {
    SWEEP_MS / 1000. / speed.clamp(0.5, 2.)
}

/// What the worker says.
enum Told {
    Read(std::result::Result<((u32, u32), bool, bool), Why>),
    /// Tiles done, of how many: "2x larger" by the model file is on its way.
    Part(usize, usize),
    /// Twice as large, the pictures, and whether the model file made it.
    Made(bool, Arc<Pair>, bool),
    Saved(std::result::Result<PathBuf, Why>),
}
enum Job {
    Make(bool),
    Save(Arc<Pair>),
}

/// As [`Original::make_with`].
type Make<'a> = dyn Fn(bool, &mut dyn FnMut(usize, usize) -> bool) -> Option<Pair> + 'a;
/// Does the jobs in turn. A new one does not wait for a running [`Job::Make`]: that one stops,
/// and is done again after it unless another size was asked for.
fn serve(
    jobs: &mpsc::Receiver<Job>,
    tell: &dyn Fn(Told),
    make: &Make<'_>,
    save: &dyn Fn(&Pair) -> std::result::Result<PathBuf, Why>,
) {
    let mut waiting = VecDeque::new();
    while let Some(job) = waiting.pop_front().or_else(|| jobs.recv().ok()) {
        match job {
            Job::Make(twice) => {
                let mut modelled = false;
                let made = make(twice, &mut |done, all| {
                    waiting.extend(jobs.try_iter());
                    modelled = done == all;
                    if waiting.is_empty() {
                        tell(Told::Part(done, all));
                    }
                    waiting.is_empty()
                });
                match made {
                    Some(pair) => tell(Told::Made(twice, Arc::new(pair), modelled)),
                    None if waiting.iter().any(|j| matches!(j, Job::Make(_))) => {}
                    None => waiting.push_back(Job::Make(twice)),
                }
            }
            Job::Save(pair) => tell(Told::Saved(save(&pair))),
        }
    }
}

/// Reads the picture once and then makes and saves what it is asked for, off the window's thread.
fn worker(path: PathBuf, jobs: mpsc::Receiver<Job>, say: mpsc::Sender<Told>, wake: impl Fn()) {
    let tell = |told| {
        let _ = say.send(told);
        wake();
    };
    let Ok(_com) = glass_sys::status::Worker::new() else {
        return tell(Told::Read(Err(Why::Broken)));
    };
    let original = match Original::read(&path) {
        Ok(original) => original,
        Err(why) => return tell(Told::Read(Err(why))),
    };
    let can = original.can_double();
    tell(Told::Read(Ok((original.size, original.shrunk, can))));
    serve(
        &jobs,
        &tell,
        &|twice, each| original.make_with(twice, each),
        &|pair| original.save(pair),
    );
}

/// The window, until it is closed. Quietly nothing when it was started any other way, as
/// administrator, or while another one is open.
pub fn window(starter: u32) -> Result<()> {
    let Some(path) = sharpen::asked() else {
        return Ok(());
    };
    let (Some(starter), Some(_one)) = (
        Starter::new(starter),
        glass_sys::preview::single("Sharpen")?,
    ) else {
        return Ok(());
    };
    let (jobs, inbox) = mpsc::channel();
    let (say, told) = mpsc::channel();
    let wake = glass_sys::preview::wake();
    std::thread::spawn(move || worker(path, inbox, say, wake));
    let area = work();
    let scale = glass_sys::preview::display().percent as f32 / 100.;
    let most = |px: i32, chrome: u32| {
        ((px.max(400) as f32 / scale * 0.8) as u32)
            .saturating_sub(chrome)
            .max(120)
    };
    let room = (
        most(area[2] - area[0], 2 * PAD),
        most(area[3] - area[1], 3 * PAD + 2 * ROW + 28),
    );
    // Reading is quick; the window opens with the right size.
    let first_word = told.recv()?;
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    let _glass = glass_core::settings_dir()
        .and_then(|d| glass_sys::preview::Changes::new(&d, glass_sys::tint::load).ok());
    let settings = glass_core::shared()?;
    let motion = || Motion::current(Preset::Snappy, "menus", |k| settings.get(k));
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let mut view = match first_word {
        Told::Read(Ok((size, shrunk, can))) => {
            let view = View::new(size, shrunk, can, room, scale);
            jobs.send(Job::Make(view.twice))?;
            Ok(view)
        }
        Told::Read(Err(why)) => Err(why),
        _ => Err(Why::Broken),
    };
    let render = |view: &std::result::Result<View, Why>, look| match view {
        Ok(view) => view.tree(&ui, look),
        Err(why) => refusal(&ui, look, *why),
    };
    let first = render(&view, look)?;
    // "2x larger" comes first, and "Same size" is never larger.
    let whole = first.size();
    let (w, h) = whole;
    let mut host = ui.host(Kind::Popup, &centred(first, whole)?, 0, false)?;
    host.animate_close();
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let at = [
        (area[0] + area[2] - px(w)) / 2,
        (area[1] + area[3] - px(h)) / 2,
    ];
    host.place(at, 0., 0)?;
    let m = px(MARGIN);
    let plate = [at[0] + m, at[1] + m, px(w) - 2 * m, px(h) - 2 * m];
    let look = look.on(glass_ui::tone_at(plate, s));
    host.set_tree(centred(render(&view, look)?, whole)?)?;
    // A shared screen or a recording does not get the picture. An old Windows refuses; then it
    // is a normal window.
    glass_sys::search::keep_from_captures(host.hwnd(), true);
    fx::prepare(&host, fx::SHEET)?;
    let focus = host.show_menu()?;
    if !host.visible() {
        return Ok(());
    }
    let mut opening = fx::open(&host, [0.5, 0.5], motion())?;
    let light = |host: &Host, m: Motion| -> Result<()> {
        if !m.instant && !m.fade {
            host.cycle(BUSY, Loop::Slide, 0., 1.4, 30, true)?;
        }
        Ok(())
    };
    if view.is_ok() {
        light(&host, motion())?;
    }
    let mut input = Input::default();
    let mut glass = glass_sys::tint::generation();
    let mut leave: Option<Instant> = None;
    // What a press holds: the knob, or the picture from this pointer and pan.
    let mut knob = false;
    let mut grab: Option<([f32; 2], [u32; 2])> = None;
    // Where the sheet is in the window, and its glide to a smaller size.
    let mut sheet = [0, 0, w, h];
    let mut shrink: Option<glass_ui::Done> = None;
    let _screen = glass_sys::screen::subscribe(glass_sys::preview::wake());
    'open: loop {
        let left = leave.map(|t| t.saturating_duration_since(Instant::now()));
        let wait = nap(left, glass_sys::screen::off());
        let wait = shrink.as_ref().map_or(wait, |s| wait.min(s.left()));
        Input::wait_events(Some(&host), &[starter.0], wait)?;
        if shrink.take_if(|s| s.finished()).is_some() {
            // The empty ring round a smaller sheet lets clicks through.
            host.hit_area(&[sheet])?;
        }
        let over = leave.is_some_and(|t| Instant::now() >= t);
        if over || starter.gone() || game_in_front() || !host.visible() {
            break;
        }
        let mut again = glass != glass_sys::tint::generation();
        glass = glass_sys::tint::generation();
        let (mut arrived, mut further) = (false, false);
        while let (Ok(told), Ok(view)) = (told.try_recv(), &mut view) {
            match told {
                Told::Part(done, all) if view.twice && view.say == Say::Working => {
                    // A second device starts its tiles at 0: the line never steps back.
                    let now = Some(done * 100 / all).max(view.percent);
                    further |= now != view.percent;
                    view.percent = now;
                    continue;
                }
                // An answer for a size he has since left is thrown away.
                // A late twin of an answer he already has must not unlock Save during a save.
                Told::Made(twice, pair, modelled)
                    if twice == view.twice && view.say == Say::Working =>
                {
                    arrived = view.pair.is_none();
                    (view.pair, view.say) = (Some(pair), Say::Ready);
                    view.modelled = modelled;
                }
                Told::Saved(Ok(_)) => {
                    view.say = Say::Saved;
                    leave = Some(Instant::now() + Duration::from_millis(1200));
                }
                Told::Saved(Err(why)) => view.say = Say::Failed(why),
                _ => continue,
            }
            again = true;
        }
        let keys = view.as_ref().map_or(vec![CANCEL], View::keys);
        while let Some(event) = input.poll(&mut host, &keys)? {
            if matches!(event, Event::Activate(CANCEL) | Event::Close) {
                break 'open;
            }
            let Ok(view) = &mut view else { continue };
            let at = input.position();
            match event {
                Event::Press(KNOB) => {
                    knob = true;
                    host.press(KNOB, true, 0.94, motion())?;
                }
                Event::Press(CANVAS) => {
                    grab = Some((at, [view.axes[0].pan, view.axes[1].pan]));
                }
                Event::Drag(..) if knob => {
                    view.line = view.line_at(at[0], w);
                    view.settle(&host)?;
                }
                Event::Drag(..) => {
                    let Some((from, pan)) = grab else { continue };
                    let mut recut = false;
                    for i in 0..2 {
                        let to = pan[i] as f32 - (at[i] - from[i]) * view.scale;
                        recut |= view.axes[i].drag(to);
                    }
                    if recut {
                        host.set_tree(centred(view.tree(&ui, look)?, whole)?)?;
                    }
                    view.settle(&host)?;
                }
                Event::Release(_) | Event::Cancel => {
                    if std::mem::take(&mut knob) {
                        host.press(KNOB, false, 1., motion())?;
                    }
                    grab = None;
                }
                Event::Activate(key @ (TWICE | SAME)) if (key == TWICE) != view.twice => {
                    if view.can_double {
                        view.twice = key == TWICE;
                        (view.pair, view.say, view.percent) = (None, Say::Working, None);
                        view.frame();
                        jobs.send(Job::Make(view.twice))?;
                        again = true;
                    }
                }
                Event::Activate(SAVE) if view.ready() => {
                    if let Some(pair) = view.pair.clone() {
                        view.say = Say::Saving;
                        jobs.send(Job::Save(pair))?;
                        again = true;
                    }
                }
                _ => {}
            }
        }
        if again || further {
            let tree = centred(render(&view, look)?, whole)?;
            let place = tree.rect_of(1).unwrap_or(sheet);
            if place == sheet {
                host.animate_tree(tree, motion())?;
            } else {
                // The click area also hides: off before the sheet moves, on once it is small.
                host.hit_area(&[])?;
                sheet = place;
                let done = host.batched(|h| h.animate_tree(tree, motion()))?;
                shrink = (sheet != [0, 0, w, h]).then_some(done);
            }
            if let Ok(view) = &view {
                view.settle(&host)?;
                if arrived {
                    view.sweep(&host, motion())?;
                }
                // (a new percentage alone does not start the light over)
                if again && view.say == Say::Working {
                    light(&host, motion())?;
                }
            }
        }
    }
    let end = host.batched(|h| fx::close(h, &mut opening, motion()))?;
    crate::cli::settle(&mut host, &mut input, &end)?;
    drop(focus);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_moves_the_mounted_piece_and_cuts_again_only_near_its_edge() {
        let mut a = Axis::new(4000, 500, 2.);
        assert_eq!((a.view, a.len, a.pan, a.from), (1000, 1500, 1500, 1250));
        assert_eq!(a.shift(), -250.);
        assert!(!a.drag(1600.) && a.from == 1250, "moved only");
        assert!(a.drag(1700.) && a.from == 1450);
        // The ends of the picture: nothing outside it, and no cutting over and over.
        assert!(a.drag(-50.) && a.pan == 0 && a.from == 0);
        assert!(!a.drag(0.));
        assert!(a.drag(9000.) && a.pan == 3000 && a.from == 2500);
        assert!(!a.drag(2990.));
        // A picture smaller than the room is all there, and does not move.
        let mut small = Axis::new(101, 500, 2.);
        assert_eq!((small.view, small.len, small.pan), (100, 101, 0));
        assert!(!small.drag(0.));
        assert_eq!(Axis::new(1, 500, 2.).view, 1);
    }
    #[test]
    fn a_smaller_sheet_stays_in_the_middle_and_the_knob_under_the_pointer() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(|_| None, 0x161a3a);
        let mut view = View::new((600, 400), false, true, (900, 500), 2.);
        let first = view.tree(&ui, look)?;
        let whole = first.size();
        let middle = |tree: &Node| -> Result<[f32; 2]> {
            let [x, y, w, h] = tree.rect_of(3).ok_or("a plate")?;
            Ok([x as f32 + w as f32 / 2., y as f32 + h as f32 / 2.])
        };
        let large = centred(first, whole)?;
        // Nothing round the largest one: the window is as big as before.
        assert_eq!(large.rect_of(1), Some([0, 0, whole.0, whole.1]));
        view.twice = false;
        view.frame();
        let small = view.tree(&ui, look)?;
        assert!(small.size().0 < whole.0 && small.size().1 < whole.1);
        let small = centred(small, whole)?;
        assert_eq!((large.size(), small.size()), (whole, whole));
        let (a, b) = (middle(&large)?, middle(&small)?);
        assert!((0..2).all(|i| (a[i] - b[i]).abs() <= 1.), "{a:?} {b:?}");
        let [x, _, w, _] = small.rect_of(CANVAS).ok_or("a picture")?;
        let at = |part: f32| view.line_at(x as f32 + w as f32 * part, whole.0);
        assert_eq!([at(-0.1), at(0.), at(0.5), at(1.)], [0., 0., 0.5, 1.]);
        Ok(())
    }
    /// The composed frames of the glide between the two sizes.
    #[test]
    fn the_sheet_shrinks_and_grows_round_its_middle_in_every_frame() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(|_| None, 0x161a3a);
        let mut view = View::new((600, 400), false, true, (900, 500), 2.);
        let whole = view.tree(&ui, look)?.size();
        let motion = Motion {
            preset: Preset::Snappy,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        };
        let mut host = ui.host(
            Kind::Popup,
            &centred(view.tree(&ui, look)?, whole)?,
            200,
            false,
        )?;
        let mut eye = glass_ui::diagnostics::Observer::proof(&host)?;
        // Left and right end of the plate (not its shadow) on the middle row, frame by frame.
        let mut ends = |host: &Host| -> Result<Vec<[usize; 2]>> {
            let (start, mut all) = (Instant::now(), Vec::new());
            while start.elapsed() < Duration::from_millis(700) {
                Input::pump(&mut [])?;
                Input::wait(host, Duration::from_millis(8))?;
                eye.inspect_fading(None, |w, h, px| {
                    let row = &px.as_chunks::<4>().0[(h / 2 * w) as usize..][..w as usize];
                    let mut on = (0..row.len()).filter(|&i| row[i][3] > 128);
                    if let Some(first) = on.next() {
                        all.push([first, on.next_back().unwrap_or(first)]);
                    }
                })?;
            }
            Ok(all)
        };
        let large = *ends(&host)?.last().ok_or("a frame")?;
        let mut last = large;
        for twice in [false, true] {
            view.twice = twice;
            view.frame();
            host.animate_tree(centred(view.tree(&ui, look)?, whole)?, motion)?;
            let all = ends(&host)?;
            assert!(all.len() > 5, "{all:?}");
            let sum = large[0] + large[1];
            for [l, r] in &all {
                assert!((l + r).abs_diff(sum) <= 8, "{l} {r} of {large:?}: {all:?}");
            }
            last = *all.last().ok_or("a frame")?;
            assert_eq!(last[0] > large[0] + 20, !twice, "{last:?} {large:?}");
        }
        assert!(last[0].abs_diff(large[0]) <= 1);
        Ok(())
    }
    #[test]
    fn the_line_sweeps_as_long_as_the_picture_edge() {
        assert_eq!([0.5, 1., 2.].map(roll_seconds), [1., 0.5, 0.25]);
    }
    /// B117: no click area while the sheet moves (it also hides), the small one once it is there.
    #[test]
    fn a_moving_sheet_is_never_cut() {
        let source = include_str!("sharpen.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        let off = body.find("host.hit_area(&[])?;").expect("off");
        let moved = body.find("h.animate_tree(tree, motion())").expect("moved");
        assert!(off < moved);
        let small = body.find("host.hit_area(&[sheet])?;").expect("small");
        assert!(
            body[..small]
                .rfind("s.finished()")
                .is_some_and(|at| small - at < 200)
        );
    }
    #[test]
    fn the_piece_is_cut_out_of_the_right_place() {
        let dots: Vec<u8> = (0..6 * 4).flat_map(|i| [i, 0, 0, 255]).collect();
        let axis = |from, len| Axis {
            from,
            len,
            ..Default::default()
        };
        let got = piece(&dots, 6, axis(2, 2), axis(1, 2));
        let firsts: Vec<u8> = got.iter().step_by(4).copied().collect();
        assert_eq!(firsts, [8, 9, 14, 15]);
    }
    fn pair(size: (u32, u32)) -> Arc<Pair> {
        let dots = |step: u32| -> Vec<u8> {
            (0..size.0 * size.1)
                .flat_map(|i| {
                    let v = if ((i % size.0) / step + (i / size.0) / step).is_multiple_of(2) {
                        60
                    } else {
                        200
                    };
                    [v, v, v, 255]
                })
                .collect()
        };
        Arc::new(Pair {
            size,
            before: dots(16),
            after: dots(8),
        })
    }
    /// A pretend model of four tiles is running when `new` arrives: what the worker says.
    fn told(new: Job) -> Vec<String> {
        let (send, jobs) = mpsc::channel();
        send.send(Job::Make(true)).expect("a job");
        let new = std::cell::Cell::new(Some((send, new)));
        let said = std::cell::RefCell::new(Vec::new());
        serve(
            &jobs,
            &|told| {
                said.borrow_mut().push(match told {
                    Told::Part(done, all) => format!("{done}/{all}"),
                    Told::Made(twice, _, modelled) => format!("made {twice} {modelled}"),
                    Told::Saved(_) => "saved".into(),
                    Told::Read(_) => "read".into(),
                })
            },
            &|twice, each| {
                for done in 0..=if twice { 4 } else { 0 } {
                    if done == 2
                        && let Some((send, job)) = new.take()
                    {
                        send.send(job).expect("a job");
                    }
                    if twice && !each(done, 4) {
                        return None;
                    }
                }
                Some(Pair {
                    size: (0, 0),
                    before: vec![],
                    after: vec![],
                })
            },
            &|_| Ok(PathBuf::new()),
        );
        said.into_inner()
    }
    #[test]
    fn a_waiting_job_stops_the_running_one_and_nothing_is_lost() {
        let whole = ["0/4", "1/4", "2/4", "3/4", "4/4", "made true true"];
        assert_eq!(told(Job::Make(false)), ["0/4", "1/4", "made false false"]);
        let saved = told(Job::Save(pair((1, 1))));
        assert_eq!(saved[..3], ["0/4", "1/4", "saved"]);
        assert_eq!(saved[3..], whole);
        let again = told(Job::Make(true));
        assert_eq!(again[..2], whole[..2]);
        assert_eq!(again[2..], whole);
    }
    /// The window's sheet, light and dark: working, ready, 2x off and a failure. Set
    /// GLASS_PICTURES to a folder to keep the pictures.
    #[test]
    fn every_state_of_the_window_fits() -> Result<()> {
        let ui = Ui::new_proof()?;
        let keep = std::env::var_os("GLASS_PICTURES").map(PathBuf::from);
        let mut ready = View::new((600, 400), false, true, (900, 500), 2.);
        (ready.pair, ready.say) = (Some(pair((1200, 800))), Say::Ready);
        let mut large = View::new((4000, 3000), true, false, (900, 500), 2.);
        (large.pair, large.say) = (Some(pair((4000, 3000))), Say::Ready);
        let mut tiny = View::new((8, 8), false, true, (900, 500), 2.);
        (tiny.pair, tiny.say) = (Some(pair((16, 16))), Say::Failed(Why::Broken));
        let mut working = View::new((600, 400), false, true, (900, 500), 2.);
        assert_eq!(working.words(), "Working…");
        working.percent = Some(40);
        assert_eq!(working.words(), "Working… 40%");
        assert_eq!(large.keys(), [CANVAS, KNOB, SAME, CANCEL, SAVE]);
        assert_eq!(working.keys(), [TWICE, SAME, CANCEL]);
        assert_eq!(ready.words(), "Larger and crisper. It adds no new detail.");
        ready.modelled = true;
        assert_eq!(ready.words(), "Larger and crisper.");
        for (name, view) in [
            ("ready", &ready),
            ("large", &large),
            ("failed", &tiny),
            ("working", &working),
        ] {
            for (shade, tone) in [("light", 0xf2ead8), ("dark", 0x161a3a)] {
                let tree = view.tree(&ui, Look::new(|_| None, tone))?;
                let (w, h) = tree.size();
                let pixels = ui.offscreen(&tree, 200)?;
                if let Some(dir) = &keep {
                    let name = dir.join(format!("sharpen-{name}-{shade}.png"));
                    glass_ui::diagnostics::png(&name, w * 2, h * 2, pixels)?;
                }
            }
        }
        let mut input = Input::default();
        let mut host = ui.host(
            Kind::Bar,
            &ready.tree(&ui, Look::new(|_| None, 0))?,
            0,
            false,
        )?;
        ready.settle(&host)?;
        assert!(input.poll(&mut host, &ready.keys())?.is_none());
        Ok(())
    }
}
