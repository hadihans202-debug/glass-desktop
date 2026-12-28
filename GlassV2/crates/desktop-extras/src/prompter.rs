//! Teleprompter: a narrow glass strip under the menu bar, near the camera, with his script
//! gliding up it. `GlassV2.exe --prompter` opens it, and closes the one that is open;
//! `--prompter-edit` is the sheet he writes in ([`script_window`]).
//!
//! It never takes the keyboard. The words are left out of screen reads, shared screens and
//! recordings BEFORE the first one is drawn; where Windows refuses that, or the screen is
//! duplicated, the strip says so and shows none. A game or a locked screen parks it, paused.
mod roll;
mod script;
pub use script::window as script_window;

use crate::{Look, MARGIN, Parts, Result, center, cover::work, rect, text};
use glass_sys::{mission::Toggle, search::keep_from_captures};
use glass_ui::{
    Appear, Axis, Curve, Event, Host, Input, Kind, Motion, Node, Paint, Preset, Ring, Role, Ui,
};
use roll::{Roll, Row};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// The open strip's name: one at a time, and asking it closes it.
const STRIP: &str = "PrompterStrip";
const W: u32 = 480;
const RADIUS: f32 = 22.;
const PAD: u32 = 16;
const TEXT_W: u32 = W - 2 * PAD;
/// The words' column shows this many rows; the one being read is the second.
const SHOWN: u32 = 4;
/// Rows lie at most this far down their column; past it the column starts over.
const PAGE: f64 = 20_000.;
const DIM: f32 = 0.7;
const COUNTDOWN: f64 = 3.;
const BUTTON: u32 = 28;

const VIEW: usize = 10;
const COLUMN: usize = 11;
const RING: usize = 12;
const NUMBER: usize = 13;
const NOTE: usize = 14;
const LINE: usize = 15;
const CONTROLS: usize = 16;
const SLOWER: usize = 20;
const PAUSE: usize = 24;
const FASTER: usize = 28;
const TOP: usize = 32;
const CLOSE: usize = 36;
const ROWS: usize = 1000;

/// Held only while the strip shows, each with Ctrl+Alt: pause, faster, slower, two lines back.
/// Closing it is the shell's own key.
const KEYS: [u32; 4] = [0x50, 0x26, 0x28, 0x25];

fn saved_speed(s: &glass_core::Settings) -> u32 {
    s.get("prompter_speed")
        .and_then(|v| v.parse().ok())
        .map_or(roll::SPEED, roll::speed)
}
/// The words' size: Small, Medium (the default) or Large.
fn size_of_words(setting: Option<&str>) -> f32 {
    match setting.map(str::to_ascii_lowercase).as_deref() {
        Some("small" | "18") => 18.,
        Some("large" | "28") => 28.,
        _ => 22.,
    }
}
fn row_height(size: f32) -> u32 {
    (size * 1.45).round() as u32
}
fn height(row_h: u32) -> u32 {
    SHOWN * row_h + 20
}

/// Why no words may show.
fn refusal(kept_out: bool, mirrored: Option<bool>) -> Option<&'static str> {
    if !kept_out {
        Some("Windows can't hide this. Not shown.")
    } else if mirrored == Some(true) {
        Some("Hidden: your screen is duplicated")
    } else {
        None
    }
}

/// What the strip draws.
#[derive(Default)]
struct Strip {
    rows: Vec<Row>,
    size: f32,
    mounted: Range<usize>,
    /// The script's height at the top of the column.
    base: f64,
    playing: bool,
    count: Option<u32>,
    note: Option<String>,
    /// Instead of the words.
    message: Option<&'static str>,
}
impl Strip {
    fn row_h(&self) -> u32 {
        row_height(self.size)
    }
    fn empty(&self, look: Look) -> Result<Node> {
        look.sheet(W, height(self.row_h()), RADIUS, vec![])
    }
    fn tree(&self, ui: &Ui, look: Look) -> Result<Node> {
        let row_h = self.row_h();
        let (h, view_h) = (height(row_h), SHOWN * row_h);
        let mut parts: Parts = Vec::new();
        if let Some(line) = self.message {
            let line = text(ui, line, 15., 500, TEXT_W, look.ink())?.keyed(LINE);
            parts.push(center(0, 0, W, h, line));
            return look.sheet(W, h, RADIUS, parts);
        }
        let mut rows = Vec::new();
        for i in self.mounted.clone() {
            let row = &self.rows[i];
            // One row of room above, so the first row starts on the reading line.
            let y = f64::from(row_h + row.y) - self.base;
            let mut line = Node::leaf(TEXT_W, row.h, Paint::Empty)?
                .keyed(ROWS + i)
                .entering(Appear::NONE);
            if !row.text.is_empty() {
                let words = text(ui, &row.text, self.size, 500, TEXT_W, look.ink())?;
                line = line.with_children(vec![center(0, 0, TEXT_W, row.h, words)])?;
            }
            rows.push((0, y.max(0.) as u32, line));
        }
        let column = Node::tall(TEXT_W, 40_000)?
            .keyed(COLUMN)
            .with_children(rows)?;
        let view = column
            .viewport(view_h)?
            .keyed(VIEW)
            .accessible("Script. Click to pause or go", Role::List);
        parts.push((PAD, (h - view_h) / 2, view));
        if let Some(n) = self.count {
            let number = text(ui, &n.to_string(), 24., 600, 40, look.ink())?.keyed(NUMBER);
            let ring = Node::leaf(64, 64, Paint::Empty)?.keyed(RING);
            parts.push(center(0, 0, W, h, ring));
            parts.push(center(0, 0, W, h, number));
        }
        if let Some(note) = &self.note {
            let words = text(ui, note, 12., 500, 260, look.ink())?;
            let (tw, th) = words.size();
            let plate = look
                .plate(tw + 20, th + 8, (th + 8) as f32 / 2., NOTE)?
                .with_children(vec![center(0, 0, tw + 20, th + 8, words)])?;
            parts.push((W - PAD - (tw + 20), 6, plate));
        }
        let buttons = [
            (SLOWER, '\u{e949}', "Slower"),
            (
                PAUSE,
                if self.playing { '\u{e769}' } else { '\u{e768}' },
                "Pause or go",
            ),
            (FASTER, '\u{e948}', "Faster"),
            (TOP, '\u{e74a}', "Back to the top"),
            (CLOSE, '\u{e8bb}', "Close"),
        ];
        let step = BUTTON + 8;
        let wide = step * buttons.len() as u32 - 8;
        let mut inside = Vec::new();
        for (i, (key, glyph, name)) in buttons.into_iter().enumerate() {
            let symbol = ui.symbol(glyph, 12., look.ink())?.keyed(key + 1);
            let button = look
                .plate(BUTTON, BUTTON, BUTTON as f32 / 2., key)?
                .accessible(name, Role::Button)
                .with_children(vec![center(0, 0, BUTTON, BUTTON, symbol)])?;
            inside.push((i as u32 * step, 0, button));
        }
        let controls = rect(wide, BUTTON, 0, 0.)?
            .keyed(CONTROLS)
            .with_children(inside)?;
        parts.push(((W - wide) / 2, h - BUTTON - 4, controls));
        look.sheet(W, h, RADIUS, parts)
    }
}

/// The window's own state while the words may show.
struct Open {
    strip: Strip,
    roll: Roll,
    speed: u32,
    /// When the movement now running ends.
    leg_end: f64,
    reading: usize,
    hover: bool,
}
impl Open {
    fn shift(&self, at: f64) -> f32 {
        -(at - self.strip.base) as f32
    }
    /// Starts the next movement from where the words are, after `wait` seconds of an eased one.
    fn glide(&mut self, host: &Host, now: f64, wait: f32) -> Result<()> {
        if wait > 0. {
            let at = self.roll.position(now);
            host.roll(COLUMN, Axis::Y, self.shift(at), wait, Curve::Out, 60)?;
            self.leg_end = now + f64::from(wait);
            return Ok(());
        }
        let at = self.roll.position(now);
        host.roll(COLUMN, Axis::Y, self.shift(at), 0., Curve::Linear, 60)?;
        self.leg_end = f64::MAX;
        if let Some((to, seconds)) = self.roll.leg(now) {
            host.roll(
                COLUMN,
                Axis::Y,
                self.shift(to),
                seconds as f32,
                Curve::Linear,
                60,
            )?;
            self.leg_end = now + seconds;
        }
        Ok(())
    }
    /// Mounts what the position needs and lights the row being read. True: drawn anew.
    fn draw(
        &mut self,
        ui: &Ui,
        look: Look,
        host: &mut Host,
        now: f64,
        motion: Motion,
    ) -> Result<bool> {
        let at = self.roll.position(now);
        let mounted = roll::mounted(&self.strip.rows, at);
        let base = ((at - PAGE / 100.).max(0.) / PAGE).floor() * PAGE;
        let moved_page = base != self.strip.base;
        let old = std::mem::replace(&mut self.strip.mounted, mounted.clone());
        self.strip.base = base;
        self.strip.playing = self.roll.playing;
        // A window that can no longer be kept out of reads gets no words.
        if !host.capture_excluded()? {
            self.strip.message = refusal(false, None);
        }
        host.set_tree(self.strip.tree(ui, look)?)?;
        if self.strip.message.is_some() {
            return Ok(true);
        }
        let reading = roll::reading(&self.strip.rows, at);
        for i in mounted.clone().filter(|i| !old.contains(i) || moved_page) {
            host.seed(ROWS + i, 1., if i == reading { 1. } else { DIM })?;
        }
        if reading != self.reading {
            for (i, to) in [(self.reading, DIM), (reading, 1.)] {
                if mounted.contains(&i) {
                    host.ease(ROWS + i, "Opacity", to, 200., Curve::Out, motion)?;
                }
            }
            self.reading = reading;
        }
        let shown = if self.hover { 1. } else { 0. };
        host.seed(CONTROLS, 1., shown)?;
        // The words stand back while it counts.
        if self.strip.count.is_some() {
            host.seed(VIEW, 1., 0.2)?;
        }
        if moved_page {
            self.glide(host, now, 0.)?;
        }
        Ok(true)
    }
}

/// The strip, until it is closed. A second start closes the open one; with no script yet it
/// opens the sheet to write one.
pub fn window() -> Result<()> {
    let Some(_one) = glass_sys::preview::single(STRIP)? else {
        glass_sys::preview::ask(STRIP)?;
        return Ok(());
    };
    let words = script::path()
        .and_then(|file| script::load(&file).ok().flatten())
        .unwrap_or_default();
    if words.trim().is_empty() {
        drop(_one);
        return script_window();
    }
    let Some(asked) = glass_sys::preview::listen(STRIP)? else {
        return Ok(());
    };
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Bar));
    let ui = Ui::new()?;
    let mut settings = glass_core::shared()?;
    let size = size_of_words(settings.get("prompter_size"));
    let speed = saved_speed(&settings);
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let motion = Motion::current(Preset::Snappy, "menus", |k| settings.get(k));

    // The window first, with no word in it.
    let mut strip = Strip {
        size,
        ..Default::default()
    };
    let mut host = ui.host(Kind::Bar, &strip.empty(look)?, 0, false)?;
    let place = |host: &mut Host| -> Result<[i32; 4]> {
        let s = host.scale();
        let px = |v: u32| (v as f32 * s).round() as i32;
        let (w, h) = (
            px(W + 2 * MARGIN),
            px(height(row_height(size)) + 2 * MARGIN),
        );
        let x = (glass_sys::preview::screen_width() - w) / 2;
        // Its plate 4 DIP under the menu bar.
        let y = work()[1] - px(MARGIN - 4);
        host.place([x, y], 0., 0)?;
        let m = px(MARGIN);
        Ok([x + m, y + m, w - 2 * m, h - 2 * m])
    };
    let plate = place(&mut host)?;
    let look = look.on(glass_ui::tone_at(plate, host.scale()));
    let kept_out = keep_from_captures(host.hwnd(), true) && host.capture_excluded()?;
    strip.message = refusal(kept_out, glass_sys::presenter::mirrored());
    if strip.message.is_none() {
        let ink = look.ink();
        strip.rows = roll::rows(&words, TEXT_W, row_height(size), |word| {
            ui.label(word, size, 500, 8192, false, ink)
                .map_or(0, |n| n.size().0)
        });
        strip.count = Some(COUNTDOWN as u32);
    }
    drop(words);
    let pace = roll::pace(&strip.rows, speed);
    let end = strip.rows.last().map_or(0., |r| f64::from(r.y));
    let mut open = Open {
        strip,
        roll: Roll::new(pace, end),
        speed,
        leg_end: f64::MAX,
        reading: 0,
        hover: false,
    };
    host.set_tree(open.strip.empty(look)?)?;
    host.seed(crate::BODY, 1., 0.)?;
    host.show_inactive()?;
    let started = Instant::now();
    let now = || started.elapsed().as_secs_f64();
    open.draw(&ui, look, &mut host, 0., motion)?;
    let come = |host: &Host| -> Result<()> {
        if !motion.fade && !motion.instant {
            host.arrive(crate::BODY, [0., -24.], motion)?;
        }
        host.seed(crate::BODY, 1., 0.)?;
        host.ease(crate::BODY, "Opacity", 1., 160., Curve::Out, motion)?;
        Ok(())
    };
    come(&host)?;
    let ring = |host: &Host, progress, ms| {
        host.ring(
            RING,
            Ring {
                progress,
                argb: look.ink(),
                width: 3.,
                ms,
                curve: Curve::Linear,
            },
            motion,
        )
    };
    let mut counting = None;
    if open.strip.message.is_none() {
        ring(&host, 1., 0.)?;
        ring(&host, 0., (COUNTDOWN * 1000.) as f32)?;
        counting = Some(COUNTDOWN);
    }
    // The message leaves by itself; so does the end of the script.
    let mut leave: Option<f64> = open.strip.message.map(|_| 5.);
    let mut note_end: Option<f64> = None;
    let mut ended = false;
    let mut shown = host.visible();
    let mut keys: Vec<Option<Toggle>> = Vec::new();
    let mut screens = glass_ui::display_generation();
    let _screen = glass_sys::screen::subscribe(glass_sys::preview::wake());
    let mut input = Input::default();
    let targets = [VIEW, SLOWER, PAUSE, FASTER, TOP, CLOSE];
    loop {
        if shown && keys.is_empty() && open.strip.message.is_none() {
            keys = KEYS.map(|vk| Toggle::key(3, vk).ok()).into();
        }
        let t = now();
        let wait = if glass_sys::screen::off() {
            Duration::MAX
        } else {
            let next = [
                Some(1.),
                counting.map(|end| (end - t).fract()),
                note_end.map(|end| end - t),
                leave.filter(|_| !open.hover).map(|end| end - t),
                open.roll.next_row(t, &open.strip.rows),
                (open.leg_end < f64::MAX && !ended).then_some(open.leg_end - t),
            ]
            .into_iter()
            .flatten()
            .fold(1.0f64, f64::min);
            Duration::from_secs_f64(next.max(0.005))
        };
        Input::wait_events(Some(&host), &asked.signals(), wait)?;
        if asked.requested() || asked.stopped() {
            break;
        }
        let t = now();
        let away = glass_sys::desktop::game_holds_screen() || glass_sys::screen::off();
        if away && shown {
            // It stays paused: no countdown goes on behind a game.
            open.roll.play(t, false);
            if counting.take().is_some() {
                open.strip.count = None;
                host.seed(VIEW, 1., 1.)?;
            }
            host.park();
            keys.clear();
            shown = false;
            continue;
        }
        if away {
            continue;
        }
        let mut redraw = false;
        if !shown {
            host.show_inactive()?;
            shown = host.visible();
            if !shown {
                continue;
            }
            come(&host)?;
            open.glide(&host, t, 0.)?;
            redraw = true;
        }
        if screens != glass_ui::display_generation() {
            screens = glass_ui::display_generation();
            place(&mut host)?;
            let why = refusal(host.capture_excluded()?, glass_sys::presenter::mirrored());
            if why.is_some() && open.strip.message.is_none() {
                open.roll.play(t, false);
                (open.strip.message, counting, leave) = (why, None, Some(t + 5.));
                open.strip.count = None;
                keys.clear();
                redraw = true;
            }
        }
        let mut pause = false;
        let mut back = 0.;
        let mut faster = 0i32;
        let mut wheel = 0.;
        while let Some(event) = input.poll(&mut host, &targets)? {
            let hover = match event {
                Event::Hover(over) => over.is_some(),
                _ => open.hover,
            };
            if hover != open.hover && open.strip.message.is_none() {
                open.hover = hover;
                let (to, ms) = if hover { (1., 100.) } else { (0., 200.) };
                host.ease(CONTROLS, "Opacity", to, ms, Curve::Out, motion)?;
                // The end's ten seconds start again once the pointer has gone.
                if ended {
                    leave = Some(t + 10.);
                }
            }
            match event {
                Event::Activate(VIEW | PAUSE) => pause = !pause,
                Event::Activate(SLOWER) => faster -= 1,
                Event::Activate(FASTER) => faster += 1,
                Event::Activate(TOP) => back = f64::MAX,
                Event::Wheel(_, delta) => {
                    wheel -= f64::from(delta) / 120. * f64::from(open.strip.row_h());
                }
                Event::Activate(CLOSE) | Event::Close => {
                    leave = Some(t);
                    open.hover = false;
                }
                _ => {}
            }
        }
        for (key, toggle) in keys.iter().enumerate() {
            if toggle.as_ref().is_some_and(Toggle::pressed) {
                match key {
                    0 => pause = !pause,
                    1 => faster += 1,
                    2 => faster -= 1,
                    _ => back = 2. * f64::from(open.strip.row_h()),
                }
            }
        }
        if leave.is_some_and(|at| t >= at && !open.hover) {
            break;
        }
        if open.strip.message.is_none() {
            if faster != 0 {
                let step = faster.saturating_mul(roll::STEP as i32);
                open.speed = roll::speed((open.speed as i32 + step).max(0) as u32);
                open.roll
                    .set_speed(t, roll::pace(&open.strip.rows, open.speed));
                let _ = settings.set("prompter_speed", &open.speed.to_string());
                open.strip.note = Some(format!("{} words a minute", open.speed));
                note_end = Some(t + 1.);
                open.glide(&host, t, 0.)?;
                redraw = true;
            }
            if back != 0. || wheel != 0. {
                open.roll.nudge(t, wheel - back);
                if ended && !open.roll.done(t) {
                    (ended, leave, open.strip.note) = (false, None, None);
                }
                // By hand it follows at once; a jump back rolls there.
                open.glide(&host, t, if back != 0. { 0.2 } else { 0. })?;
                redraw = true;
            }
            if pause && counting.is_none() && !ended {
                if open.roll.playing {
                    // It rolls out softly instead of stopping dead.
                    let soft = roll::pace(&open.strip.rows, open.speed) * 0.1;
                    open.roll.play(t, false);
                    open.roll.nudge(t, soft);
                    open.glide(&host, t, 0.2)?;
                } else {
                    open.roll.play(t, true);
                    open.glide(&host, t, 0.)?;
                }
                redraw = true;
            }
            if let Some(end) = counting {
                let left = (end - t).ceil().max(0.) as u32;
                if left == 0 {
                    (counting, open.strip.count) = (None, None);
                    host.ease(VIEW, "Opacity", 1., 200., Curve::Out, motion)?;
                    open.roll.play(t, true);
                    open.glide(&host, t, 0.)?;
                    redraw = true;
                } else if open.strip.count != Some(left) {
                    open.strip.count = Some(left);
                    redraw = true;
                }
            }
            if t >= open.leg_end {
                open.glide(&host, t, 0.)?;
            }
            if note_end.is_some_and(|at| t >= at) {
                note_end = None;
                if !ended {
                    open.strip.note = None;
                    redraw = true;
                }
            }
            if !ended && open.roll.playing && open.roll.done(t) {
                ended = true;
                open.strip.note = Some("End of script".into());
                leave = Some(t + 10.);
                redraw = true;
            }
        }
        let at = open.roll.position(t);
        let moved = open.strip.message.is_none()
            && (roll::reading(&open.strip.rows, at) != open.reading
                || roll::mounted(&open.strip.rows, at) != open.strip.mounted);
        if redraw || moved {
            open.draw(&ui, look, &mut host, t, motion)?;
        }
    }
    drop(keys);
    if host.visible() && shown {
        let out = glass_ui::Appear {
            ms: 120.,
            scale: 1.,
            ..glass_ui::Appear::EXIT
        };
        let end = host.batched(|h| h.leave(crate::BODY, out, motion))?;
        crate::cli::settle(&mut host, &mut input, &end)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_word_shows_unless_the_window_is_hidden_from_others() {
        assert_eq!(refusal(true, Some(false)), None);
        assert_eq!(refusal(true, None), None);
        assert!(refusal(true, Some(true)).is_some_and(|w| w.contains("duplicated")));
        assert!(refusal(false, Some(false)).is_some_and(|w| w.contains("Not shown")));
        let source = include_str!("prompter.rs");
        let body = &source[source.find("\npub fn window(").expect("window")..];
        let body = &body[..body.find("\n}").expect("end")];
        let at = |s: &str| body.find(s).expect("in window");
        assert!(at("keep_from_captures(") < at("roll::rows("));
        assert!(at("capture_excluded()") < at("roll::rows("));
        assert!(at("roll::rows(") < at("open.draw("));
        assert!(!body.contains("show_menu"));
        assert!(
            body.contains("h.leave(crate::BODY"),
            "words go before glass"
        );
    }
    #[test]
    fn the_settings() {
        assert_eq!(size_of_words(None), 22.);
        assert_eq!(size_of_words(Some("Small")), 18.);
        assert_eq!(size_of_words(Some("large")), 28.);
        assert_eq!(height(row_height(22.)), 148);
    }
    /// Every size, light and dark, 100 and 200 %. Set GLASS_PICTURES to a folder to keep the
    /// pictures.
    #[test]
    fn every_button_and_line_fits() -> Result<()> {
        let ui = Ui::new_proof()?;
        let keep = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        for size in [18., 22., 28.] {
            let words = "Good morning. Today I will show what is new, and then we talk. \n\n";
            let rows = roll::rows(&words.repeat(20), TEXT_W, row_height(size), |w| {
                ui.label(w, size, 500, 8192, false, 0)
                    .map_or(0, |n| n.size().0)
            });
            let mut strip = Strip {
                mounted: roll::mounted(&rows, 0.),
                rows,
                size,
                note: Some("140 words a minute".into()),
                ..Default::default()
            };
            for (shade, tone) in [("light", 0xf2ead8), ("dark", 0x161a3a)] {
                for (state, count, message) in [
                    ("go", None, None),
                    ("count", Some(3), None),
                    ("hidden", None, refusal(false, None)),
                ] {
                    (strip.count, strip.message) = (count, message);
                    let tree = strip.tree(&ui, Look::new(|_| None, tone))?;
                    let h = height(row_height(size));
                    assert_eq!(tree.size(), (W + 2 * MARGIN, h + 2 * MARGIN));
                    for percent in [100, 200] {
                        let pixels = ui.offscreen(&tree, percent)?;
                        if let Some(dir) = &keep {
                            let (w, h) = tree.size();
                            let name = format!("prompter-{state}-{size}-{shade}-{percent}.png");
                            glass_ui::diagnostics::png(
                                &dir.join(name),
                                w * percent / 100,
                                h * percent / 100,
                                pixels,
                            )?;
                        }
                    }
                }
            }
        }
        // The column moves and its rows light on a hidden window that nothing else can read.
        let mut strip = Strip {
            size: 22.,
            rows: roll::rows(&"word ".repeat(300), TEXT_W, 32, |w| 8 * w.len() as u32),
            ..Default::default()
        };
        let look = Look::new(|_| None, 0x161a3a);
        let mut host = ui.host(Kind::Bar, &strip.empty(look)?, 100, false)?;
        assert!(keep_from_captures(host.hwnd(), true) && host.capture_excluded()?);
        let pace = roll::pace(&strip.rows, 130);
        strip.base = 0.;
        let mut open = Open {
            roll: Roll::new(pace, 2000.),
            strip,
            speed: 130,
            leg_end: f64::MAX,
            reading: 0,
            hover: false,
        };
        let motion = Motion::current(Preset::Snappy, "menus", |_| None);
        open.draw(&ui, look, &mut host, 0., motion)?;
        open.roll.play(0., true);
        open.glide(&host, 0., 0.)?;
        assert!(open.leg_end > 0. && open.leg_end < f64::MAX);
        open.draw(&ui, look, &mut host, 30., motion)?;
        assert!(open.reading > 0 && open.strip.mounted.len() <= 12);
        Ok(())
    }
}
