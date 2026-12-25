//! The HUD: one 230 x 50 DIP glass pill at the top centre that updates in place, for
//! volume, brightness, the microphone, the keyboard light and the charger. Volume: the
//! speaker's waves and ripples at the fill's edge (owner's pick "waves"). Brightness: the bar
//! fills while the sun's rays spin and grow.
use crate::keys;
use crate::logic::{Kind, Level, waves};
use crate::look::{Look, rect};
use glass_ui::{Accent, Host, Kind as Window, Motion, Node, Paint, Transform, Ui};
use std::time::{Duration, Instant};
use windows::{
    Foundation::{IReference, PropertyValue, TimeSpan},
    core::{Interface, Result},
};
use windows_numerics::{Vector2, Vector3};

pub const W: u32 = 230;
pub const H: u32 = 50;
pub const TRACK: u32 = 118;
const ICON: u32 = 22;
const MID: u32 = 16 + ICON + 12;
/// Width of the value slot ("100", "Mute", "Medium").
const VALUE: u32 = 40;
// Keys.
const ROOT: usize = 1;
const ROW: usize = 2;
const SPEAKER: usize = 3;
const SUN: usize = 4;
const TRACK_KEY: usize = 6;
const FILL: usize = 7;
const RIPPLE: usize = 8;
const RAY_WRAP: usize = 10;
const RAY: usize = 20;

/// "Mute" and "Mic muted".
const WORD: usize = 32;
/// The numbers and other words: each new one takes the other key, so the old one leaves on its
/// own layer and the new one waits for it (glass-ui's hand-over).
const VALUES: [usize; 2] = [9, 33];
/// The old number is below 5 % when the new one starts (75 % of this), and gone before the
/// shortest gap between two rolls.
const VALUE_OUT: glass_ui::Appear = glass_ui::Appear {
    ms: 80.,
    delay: 0.,
    offset: [0., -4.],
    scale: 1.,
    curve: glass_ui::Curve::Standard,
};
const VALUE_IN: glass_ui::Appear = glass_ui::Appear {
    ms: 150.,
    offset: [0., 4.],
    curve: glass_ui::Curve::Out,
    ..VALUE_OUT
};
const FRAME: usize = 50;
/// The pill's rise (DIP). Its window has this much margin and no root clip, so the
/// rise is drawn instead of cut, with no clear strip in the tree (H-B1-1).
pub const RISE: u32 = 6;
/// Toast/HUD entrance (spec): rise 6 DIP and fade in, 200 ms ease-out.
pub const ENTER: glass_ui::Appear = glass_ui::Appear {
    ms: 200.,
    delay: 0.,
    offset: [0., RISE as f32],
    scale: 1.,
    curve: glass_ui::Curve::Out,
};
/// Owner's pick (D7): another control's row rolls in from below while the old one rolls
/// away over the top, squashed like the edge of a drum.
const ROLL_IN: glass_ui::Appear = glass_ui::Appear {
    ms: 220.,
    delay: 0.,
    offset: [0., 12.],
    scale: 1.,
    curve: glass_ui::Curve::Out,
};
const ROLL_OUT: glass_ui::Appear = glass_ui::Appear {
    ms: 150.,
    offset: [0., -12.],
    curve: glass_ui::Curve::Leave,
    ..ROLL_IN
};
const SQUASH: f32 = 0.6;
/// Keys of two rows in a roll lie this far apart: a shared key would move out of the old row.
const TURN: usize = 1000;
/// Scale.Y between two ends beside a roll's slide. Keyframes only: a set scale would make
/// the engine's own exit start a Scale animation over this one.
fn squash(
    row: &windows::UI::Composition::ContainerVisual,
    [from, to]: [f32; 2],
    slide: glass_ui::Appear,
    motion: Motion,
) -> Result<()> {
    let (c, size) = (row.Compositor()?, row.Size()?);
    row.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    let total = slide.delay + slide.ms;
    a.InsertKeyFrame(0., from)?;
    a.InsertKeyFrame(slide.delay / total, from)?;
    let [x1, y1, x2, y2] = slide.curve.bezier().unwrap_or([0., 0., 1., 1.]);
    let ease = c.CreateCubicBezierEasingFunction(Vector2::new(x1, y1), Vector2::new(x2, y2))?;
    a.InsertKeyFrameWithEasingFunction(1., to, &ease)?;
    a.SetDuration(TimeSpan {
        Duration: (total / motion.speed * 1e4) as i64,
    })?;
    row.StartAnimation(windows::core::h!("Scale.Y"), &a)
}

/// The window's tree: the pill (key 1) in a transparent root, so it moves on its own layer.
pub(crate) fn framed(face: Node) -> Result<Node> {
    Node::leaf(W, H, Paint::Empty)?
        .keyed(FRAME)
        .transparent()
        .with_children(vec![(0, 0, face)])
}

/// The symbol in the icon slot (the sun is drawn, not a symbol).
pub(crate) fn icon(level: Level) -> Option<char> {
    Some(match level.kind {
        Kind::Volume if level.flag => '\u{e74f}',
        Kind::Volume => {
            ['\u{e992}', '\u{e993}', '\u{e994}', '\u{e995}'][waves(level.value, false) as usize]
        }
        Kind::Brightness => return None,
        Kind::Mic if level.flag => '\u{ec54}',
        Kind::Mic => '\u{e720}',
        Kind::Keyboard => '\u{e765}',
        Kind::Mode => crate::logic::mode_of(level.value).1,
        Kind::Charger => {
            let tenth = (level.value * 10.).round().clamp(0., 10.) as usize;
            if level.flag {
                [
                    0xe85a, 0xe85b, 0xe85c, 0xe85d, 0xe85e, 0xe85f, 0xe860, 0xe861, 0xe862, 0xe83e,
                    0xea93,
                ]
            } else {
                [
                    0xe850, 0xe851, 0xe852, 0xe853, 0xe854, 0xe855, 0xe856, 0xe857, 0xe858, 0xe859,
                    0xe83f,
                ]
            }
            .map(|c| char::from_u32(c).unwrap_or(' '))[tenth]
        }
    })
}
pub(crate) fn has_track(kind: Kind) -> bool {
    matches!(kind, Kind::Volume | Kind::Brightness | Kind::Charger)
}
pub(crate) fn value_text(level: Level) -> String {
    let n = (level.value * 100.).round() as u32;
    match level.kind {
        Kind::Volume if level.flag => "Mute".into(),
        Kind::Mic | Kind::Mode => String::new(),
        Kind::Keyboard => crate::logic::keyboard_name(level.value).into(),
        Kind::Charger => format!("{n}%"),
        _ => n.to_string(),
    }
}
/// The layer of the value: a word and a number are two things, so one leaves before the other
/// comes in its place.
fn value_key(level: Level, number: usize) -> usize {
    let word = level.flag && matches!(level.kind, Kind::Volume | Kind::Mic);
    if word { WORD } else { VALUES[number % 2] }
}
fn fill_x(value: f32, scale: f32) -> f32 {
    ((value - 1.) * TRACK as f32 * scale).round()
}
/// The glint rides inside the fill, so the same clip and spring determine its
/// position even during a reversal. No new clock, hit target or panel transform.
fn level_tip(width: u32, base: u32, key: usize) -> Result<Node> {
    let bar = rect(width, 6, base, 3.)?.keyed(key);
    let shine = if glass_core::luminance(base) > 0.32 {
        0xb02e76bd
    } else {
        0xc592d9ff
    };
    let shine = glass_sys::tint::hue(shine, glass_sys::tint::grey(shine));
    let bead = rect(8, 4, shine, 2.)?.keyed(60 + key).with_children(vec![(
        3,
        1,
        rect(4, 2, 0xdeffffff, 1.)?.keyed(120 + key),
    )])?;
    bar.with_children(vec![(width - 9, 1, bead)])
}
/// The pill. `device`: the output's short name for the caption (volume only).
fn rolling(value: Node) -> Node {
    value.entering(VALUE_IN).leaving(VALUE_OUT)
}
pub fn face(ui: &Ui, look: &Look, level: Level, device: Option<&str>) -> Result<Node> {
    face_at(ui, look, level, device, [0, 0])
}
/// `base` is added to every key of the row, so a roll can hold two rows at once; `number` counts
/// the numbers rolled so far.
fn face_at(
    ui: &Ui,
    look: &Look,
    level: Level,
    device: Option<&str>,
    [base, number]: [usize; 2],
) -> Result<Node> {
    let value_key = value_key(level, number) + base;
    let (ink, soft) = (look.ink(), look.muted_ink());
    let red = level.flag && matches!(level.kind, Kind::Volume | Kind::Mic);
    let plugged = level.flag && level.kind == Kind::Charger;
    let mut row: Vec<(u32, u32, Node)> = vec![];
    let center = |n: &Node, x: u32, y: u32, w: u32, h: u32| {
        let (a, b) = n.size();
        (x + w.saturating_sub(a) / 2, y + h.saturating_sub(b) / 2)
    };
    if let Some(c) = icon(level) {
        let (_, _, light, dark) = crate::logic::mode_of(level.value);
        let tint = if red {
            look.red()
        } else if level.kind == Kind::Mode {
            look.legible(glass_sys::tint::hue(
                if look.light() { light } else { dark },
                ink,
            ))
        } else if plugged {
            look.green()
        } else {
            ink
        };
        let glyph = ui.symbol(c, 20., tint)?.keyed(SPEAKER + base);
        let (x, y) = center(&glyph, 16, 0, ICON, H);
        row.push((x, y, glyph));
    } else {
        let mut sun = vec![(7, 7, rect(8, 8, ink, 4.)?.keyed(5 + base))];
        for i in 0..8 {
            let ray = rect(2, 5, ink, 1.)?.keyed(RAY + i + base);
            sun.push((
                0,
                0,
                Node::leaf(ICON, ICON, Paint::Empty)?
                    .keyed(RAY_WRAP + i + base)
                    .with_children(vec![(10, 0, ray)])?,
            ));
        }
        let sun = Node::leaf(ICON, ICON, Paint::Empty)?
            .keyed(SUN + base)
            .with_children(sun)?;
        row.push((16, (H - ICON) / 2, sun));
    }
    // Bar row (16 DIP, track centred) over the caption; the block is centred in the pill.
    let top = 9;
    match level.kind {
        k if has_track(k) => {
            let fill = level_tip(TRACK, if plugged { look.green() } else { ink }, FILL + base)?;
            let track = rect(TRACK, 6, look.track(), 3.)?
                .keyed(TRACK_KEY + base)
                .with_children(vec![(0, 0, fill)])?;
            row.push((MID, top + 5, track));
            row.push((
                MID,
                top,
                Node::leaf(TRACK, 16, Paint::Empty)?.keyed(RIPPLE + base),
            ));
        }
        // Owner's pick: a little keyboard whose keys light up (Off, Low, Med, High).
        Kind::Keyboard => row.extend(keys::nodes(base)?.map(|n| (MID, 6, n))),
        _ => {
            let word = match level.kind {
                Kind::Mode => crate::logic::mode_of(level.value).0,
                _ if level.flag => "Mic muted",
                _ => "Mic on",
            };
            let label = ui.label(
                word,
                13.,
                600,
                TRACK,
                false,
                if red { look.red() } else { ink },
            )?;
            let (_, ly) = center(&label, 0, top, 0, 16);
            row.push((MID, ly, rolling(label.keyed(value_key))));
        }
    }
    let mut x = MID;
    let caption = match (level.kind, device) {
        (Kind::Volume, Some(name)) => {
            let g = ui.symbol(
                if crate::logic::headphones(name) {
                    '\u{e7f6}'
                } else {
                    '\u{e7f5}'
                },
                10.,
                soft,
            )?;
            let (_, gy) = center(&g, 0, top + 18, 0, 15);
            let gw = g.size().0;
            row.push((x, gy, g.keyed(31 + base)));
            x += gw + 5;
            crate::logic::short_name(name).unwrap_or_else(|| "Volume".into())
        }
        (Kind::Volume, None) => "Volume".into(),
        (Kind::Brightness, _) => "Brightness".into(),
        (Kind::Mic, _) => "Microphone".into(),
        (Kind::Mode, _) => "Power mode".into(),
        (Kind::Keyboard, _) => "Keyboard light".into(),
        (Kind::Charger, _) if level.flag => "Plugged in".into(),
        (Kind::Charger, _) => "On battery".into(),
    };
    let caption = ui.label(&caption, 11., 450, MID + TRACK - x, false, soft)?;
    let (_, cy) = center(&caption, 0, top + 18, 0, 15);
    row.push((x, cy, caption.keyed(30 + base)));
    let text = value_text(level);
    if !text.is_empty() {
        let value = ui.label(
            &text,
            13.,
            600,
            40,
            true,
            if red { look.red() } else { ink },
        )?;
        let (vw, vh) = value.size();
        // "9" and "100" share one right-aligned slot, so the number rolls in place
        // instead of the slot resizing (H-B4-2).
        let value = if vw <= VALUE {
            value.fixed_width(VALUE, glass_ui::Align::End)?
        } else {
            value
        };
        let vw = value.size().0;
        row.push((
            W - 16 - vw,
            (top + 8).saturating_sub(vh / 2),
            rolling(value.keyed(value_key)),
        ));
    }
    let row = Node::leaf(W, H, Paint::Empty)?
        .keyed(ROW + base)
        .entering(ROLL_IN)
        .leaving(ROLL_OUT)
        .with_children(row)?;
    look.glass(W, H, (H / 2) as f32, ROOT)?
        .with_children(vec![(0, 0, row)])
}

/// A scalar spring from the compositor's current value (interruptible), or a set value.
pub fn spring(
    layer: &windows::UI::Composition::ContainerVisual,
    key: &str,
    to: f32,
    motion: Motion,
) -> Result<()> {
    let key = windows::core::HSTRING::from(key);
    if motion.instant || motion.fade {
        layer.StopAnimation(&key)?;
        let a = layer.Compositor()?.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0., to)?;
        a.InsertKeyFrame(1., to)?;
        a.SetDuration(TimeSpan { Duration: 10_000 })?;
        return layer.StartAnimation(&key, &a);
    }
    let s = layer.Compositor()?.CreateSpringScalarAnimation()?;
    let (period, damping) = motion.preset.params();
    s.SetPeriod(TimeSpan {
        Duration: (period / motion.speed / std::f32::consts::TAU * 1e7) as i64,
    })?;
    s.SetDampingRatio(damping)?;
    let goal: IReference<f32> = PropertyValue::CreateSingle(to)?.cast()?;
    s.SetFinalValue(&goal)?;
    layer.StartAnimation(&key, &s)
}

/// Compositor state the layout can't express: the track's clip, the fill's position, the
/// rays' angle and length, the sun's turn. Instant for pictures, springs on screen.
pub struct Parts {
    fill: Option<Transform>,
    rays: Vec<(Transform, [f32; 2])>,
    base: usize,
}
impl Parts {
    pub fn new(host: &Host, level: Level) -> Result<Self> {
        Self::new_at(host, level, 0)
    }
    fn new_at(host: &Host, level: Level, base: usize) -> Result<Self> {
        let s = host.scale();
        let mut rays = vec![];
        if level.kind == Kind::Keyboard {
            keys::still(host, base, level.value)?;
        }
        if !has_track(level.kind) {
            return Ok(Self {
                fill: None,
                rays,
                base,
            });
        }
        let track = host.layer(TRACK_KEY + base)?;
        let c = track.Compositor()?;
        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.SetSize(Vector2::new(TRACK as f32 * s, 6. * s))?;
        geo.SetCornerRadius(Vector2::new(3. * s, 3. * s))?;
        track.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
        if level.kind == Kind::Brightness {
            let sun = host.layer(SUN + base)?;
            sun.SetCenterPoint(Vector3::new(11. * s, 11. * s, 0.))?;
            for i in 0..8 {
                let wrap = host.layer(RAY_WRAP + i + base)?;
                wrap.SetCenterPoint(Vector3::new(11. * s, 11. * s, 0.))?;
                wrap.SetRotationAngleInDegrees(45. * i as f32)?;
                let ray = RAY + i + base;
                let rest = host.layer(ray)?.Offset()?;
                rays.push((host.anchored(ray, [0.5, 1.])?, [rest.X, rest.Y]));
            }
        }
        Ok(Self {
            fill: Some(host.anchored(FILL + base, [0., 0.])?),
            rays,
            base,
        })
    }
    pub fn apply(&mut self, host: &Host, level: Level, motion: Motion) -> Result<()> {
        let s = host.scale();
        if let Some(fill) = &mut self.fill {
            // The level glides (~450 ms, no overshoot) rather than snapping to the key.
            fill.target(
                [fill_x(level.value, s), 0.],
                [1., 1.],
                Motion {
                    preset: glass_ui::Preset::Gentle,
                    ..motion
                },
            )?;
            // Muted: the bar stays at its level, dimmed (V1).
            let dim = if level.flag && level.kind == Kind::Volume {
                0.35
            } else {
                1.
            };
            spring(host.layer(TRACK_KEY + self.base)?, "Opacity", dim, motion)?;
        }
        if level.kind == Kind::Brightness {
            let grow = 0.4 + 0.6 * level.value;
            for (t, base) in &mut self.rays {
                t.target(*base, [1., grow], motion)?;
            }
            spring(
                host.layer(SUN + self.base)?,
                "RotationAngleInDegrees",
                30. * level.value,
                motion,
            )?;
        }
        Ok(())
    }
}

/// The on-screen HUD. Created once, hidden between uses, never activated.
pub struct Hud<'a> {
    pub host: Host<'a>,
    parts: Parts,
    look: Look,
    shown: Option<Level>,
    device: Option<String>,
    ripple: Option<Accent>,
    rippled: Option<Instant>,
    /// When the shown text last changed.
    changed: Option<Instant>,
    /// The keyboard light last shown: the next glow starts from it.
    // shortcut: stale when the light changed with no pill (in a game), fix when a glow looks wrong.
    keys_lit: f32,
    /// "Pill rolls between controls" (anim_hud_roll).
    pub roll: bool,
    /// How many rolls so far. It only grows: a key that is still leaving is never used again.
    turns: usize,
    /// How many numbers have rolled so far.
    number: usize,
    /// The exit's springs: the window is hidden when the compositor reports them landed.
    pub closing: Option<glass_ui::Done>,
}
fn origin(host: &Host) -> [i32; 2] {
    let d = glass_sys::preview::display();
    let s = host.scale();
    [
        (d.pixels - (W as f32 * s).round() as i32) / 2,
        d.preview_y(32) + (2. * s).round() as i32,
    ]
}
impl<'a> Hud<'a> {
    pub fn new(ui: &'a Ui, look: Look) -> Result<Self> {
        let level = Level {
            kind: Kind::Volume,
            value: 0.5,
            flag: false,
        };
        let mut host = ui.host(
            Window::Overlay,
            &framed(face(ui, &look, level, None)?)?,
            0,
            false,
        )?;
        host.clip_root(false)?;
        let at = origin(&host);
        host.place(at, (H / 2) as f32, RISE as u16)?;
        Ok(Self {
            parts: Parts::new(&host, level)?,
            host,
            look,
            shown: None,
            device: None,
            ripple: None,
            rippled: None,
            changed: None,
            keys_lit: 0.,
            roll: false,
            turns: 0,
            number: 0,
            closing: None,
        })
    }
    pub fn device(&mut self, name: String) {
        self.device = Some(name);
    }
    /// Show (first == true) or update in place.
    pub fn set(&mut self, ui: &'a Ui, level: Level, first: bool, motion: Motion) -> Result<()> {
        if first {
            // Not pumped while hidden: catch up on a scale change before drawing.
            self.host.sync_dpi()?;
            // One look at its place before the first frame: the tone, and the rim's picture.
            if self.closing.is_none() {
                let ([x, y], s) = (origin(&self.host), self.host.scale());
                let [w, h] = [W, H].map(|v| (v as f32 * s).round() as i32);
                self.look = self.look.worn(glass_ui::tone_at([x, y, w, h], s));
            }
        }
        let before = self.shown;
        let kind_changed = before.is_none_or(|b| b.kind != level.kind);
        let rolls = self.roll && before.is_some() && kind_changed && !first && !motion.instant;
        // Cloned: the departing row's key is gone from the host after `animate_tree`.
        let leaving = rolls
            .then(|| self.host.layer(ROW + self.turns * TURN).cloned())
            .transpose()?;
        self.turns += usize::from(rolls);
        let base = self.turns * TURN;
        let same = before.filter(|b| b.kind == level.kind && !first);
        let glyph_changed = same.is_some_and(|b| icon(b) != icon(level));
        // The text rolls to its new number (spec: digits roll). What is drawn, not the raw float.
        let word = |l: Level| match l.kind {
            Kind::Mode => crate::logic::mode_of(l.value).0.to_string(),
            _ => value_text(l),
        };
        let value_changed = same.is_some_and(|b| b.value != level.value || b.flag != level.flag);
        let text_changed = same.is_some_and(|b| word(b) != word(level) || b.flag != level.flag);
        if text_changed && !motion.instant {
            // A held key (30 a second) swaps the number in place: it stays readable, and the
            // roll that brought it goes on.
            let burst = Duration::from_secs_f32(0.12 / motion.speed);
            let changed = self.changed.replace(Instant::now());
            self.number += usize::from(changed.is_none_or(|t| t.elapsed() >= burst));
        }
        let device = self.device.as_deref();
        let keys = [base, self.number];
        let tree = framed(face_at(ui, &self.look, level, device, keys)?)?;
        if let Some(old) = leaving {
            self.ripple = None;
            self.host.animate_tree(tree, motion)?;
            if !motion.fade {
                let delay = self.host.held(ROW + base);
                squash(&old, [1., SQUASH], ROLL_OUT, motion)?;
                let slide = glass_ui::Appear { delay, ..ROLL_IN };
                squash(self.host.layer(ROW + base)?, [SQUASH, 1.], slide, motion)?;
            }
        } else if glyph_changed || value_changed {
            self.host.animate_tree(tree, motion)?;
            if glyph_changed {
                self.host.reveal(SPEAKER + base, false, motion)?;
            }
        } else {
            self.host.set_tree(tree)?;
        }
        if kind_changed || first {
            self.parts = Parts::new_at(&self.host, level, base)?;
        }
        // The fill and rays glide from where they were, unless the HUD is just appearing.
        let quiet = Motion {
            instant: true,
            ..motion
        };
        self.parts.apply(
            &self.host,
            level,
            if first || kind_changed { quiet } else { motion },
        )?;
        if level.kind == Kind::Keyboard {
            let fresh = kind_changed || first;
            if fresh {
                keys::still(&self.host, base, self.keys_lit)?;
            }
            if fresh || value_changed {
                keys::glow(&self.host, base, level.value, motion)?;
            }
            self.keys_lit = level.value;
        }
        if kind_changed && !first && !rolls {
            self.host.seed(ROW + base, 1., 0.)?;
            self.host
                .anchored(ROW + base, [0.5, 0.5])?
                .opacity(1., motion)?;
        }
        if first {
            self.closing = None;
            let at = origin(&self.host);
            self.host.place(at, (H / 2) as f32, RISE as u16)?;
            if motion.instant {
                self.host.seed(ROOT, 1., 1.)?;
            } else {
                // Rises 6 DIP into place with a fade, inside its own clear strip.
                self.host.seed(ROOT, 1., 0.)?;
                self.host.transition(ROOT, ENTER, false, motion)?;
            }
            self.host.show_inactive()?;
        }
        if level.kind == Kind::Volume
            && !level.flag
            && !first
            && self
                .rippled
                .is_none_or(|t| t.elapsed() > Duration::from_millis(120))
        {
            self.ripple = self.host.waves(RIPPLE + base, level.value, motion)?;
            self.rippled = Some(Instant::now());
        }
        self.shown = Some(level);
        Ok(())
    }
    /// Fades and shrinks a little; the window is hidden when that has finished.
    pub fn away(&mut self, motion: Motion) -> Result<()> {
        self.shown = None;
        self.ripple = None;
        if motion.instant {
            self.host.conceal();
            return Ok(());
        }
        let mut t = self.host.anchored(ROOT, [0.5, 0.5])?;
        self.closing = Some(self.host.batched(|_| {
            if !motion.fade {
                t.target([0., 0.], [0.96, 0.96], motion)?;
            }
            t.opacity(0., motion)
        })?);
        Ok(())
    }
    pub fn tick(&mut self) {
        if self.closing.as_ref().is_some_and(glass_ui::Done::finished) {
            self.closing = None;
            self.host.conceal();
        }
    }
}

#[test]
fn pill_rises_in_its_window_margin() -> Result<()> {
    let ui = Ui::new_proof()?;
    let level = Level {
        kind: Kind::Volume,
        value: 0.5,
        flag: false,
    };
    let look = Look::new(&crate::look::Settings::default(), 0xcccccc);
    let tree = framed(face(&ui, &look, level, None)?)?;
    // No clear strip: the rise travels in the unclipped window margin.
    assert_eq!(tree.size(), (W, H));
    assert_eq!(ENTER.offset, [0., RISE as f32]);
    assert_eq!((ENTER.ms, ENTER.scale), (200., 1.));
    Ok(())
}

#[test]
fn highlight_follows_the_clipped_fill_and_the_keyboard_has_its_layers() -> Result<()> {
    let ui = Ui::new_proof()?;
    for tone in [0x182233, 0xfcfcfc] {
        let look = Look::new(&crate::look::Settings::default(), tone);
        for kind in [Kind::Volume, Kind::Brightness, Kind::Charger] {
            let level = Level {
                kind,
                value: 0.5,
                flag: false,
            };
            let tree = face(&ui, &look, level, None)?;
            let track = tree.children()[0]
                .children()
                .iter()
                .find(|n| n.size() == (TRACK, 6))
                .expect("track");
            let fill = &track.children()[0];
            let tip = &fill.children()[0];
            assert_eq!(tip.origin().0 + tip.size().0, TRACK - 1);
            for (value, expected) in [(0., -2), (0.02, 3), (0.5, 116), (1., 234)] {
                let edge = (tip.origin().0 + tip.size().0) as i32 * 2 + fill_x(value, 2.) as i32;
                assert_eq!(edge, expected);
            }
        }
        for lit in 0..=3 {
            let tree = face(
                &ui,
                &look,
                Level {
                    kind: Kind::Keyboard,
                    value: lit as f32 / 3.,
                    flag: false,
                },
                None,
            )?;
            let layers = tree.children()[0].children().iter();
            let layers = layers.filter(|n| n.size() == (keys::W, keys::H));
            assert_eq!(layers.count(), 1 + keys::RINGS);
        }
    }
    Ok(())
}

#[test]
fn mono_hud_has_no_hue_but_mute_stays_red() -> Result<()> {
    use glass_sys::tint;
    fn inks(n: &Node, out: &mut Vec<u32>) {
        if let glass_ui::Paint::Text { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| inks(c, out));
    }
    let ui = Ui::new_proof()?;
    let look = Look::new(&crate::look::Settings::default(), 0x182233);
    let shown = |kind, flag| -> Result<Vec<u32>> {
        let level = Level {
            kind,
            value: 0.5,
            flag,
        };
        let mut all = vec![];
        inks(&face(&ui, &look, level, None)?, &mut all);
        Ok(all)
    };
    let (green, red) = (look.green(), look.red());
    assert!(shown(Kind::Charger, true)?.contains(&green));
    tint::force_switches(Some(tint::MONO));
    let charger = shown(Kind::Charger, true)?;
    let muted = shown(Kind::Volume, true)?;
    tint::force_switches(None);
    assert!(!charger.contains(&green));
    assert!(muted.contains(&red));
    Ok(())
}

#[test]
fn a_held_key_swaps_the_number_and_one_press_still_rolls() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(&crate::look::Settings::default(), 0x182233);
    let mut hud = Hud::new(&ui, look)?;
    let live = Motion {
        preset: glass_ui::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // first == false throughout: nothing is ever shown.
    let mut set = |value: f32| -> Result<(usize, f32)> {
        let level = Level {
            kind: Kind::Volume,
            value,
            flag: false,
        };
        hud.set(&ui, level, false, live)?;
        // The one number that stays, and how long it waits for the old one to go.
        let mut on = VALUES.into_iter().filter(|k| hud.host.layer(*k).is_ok());
        let (Some(key), None) = (on.next(), on.next()) else {
            panic!("two numbers in one place")
        };
        assert_eq!(hud.host.layer(key)?.Children()?.Count()?, 1, "one text");
        Ok((key, hud.host.held(key)))
    };
    let (first, _) = set(0.50)?;
    assert_eq!(set(0.501)?.0, first, "the same shown number never rolls");
    let (second, wait) = set(0.52)?;
    assert_ne!(second, first, "one press rolls");
    let left = 1. - VALUE_OUT.curve.at(wait / VALUE_OUT.ms);
    assert!(left < 0.05, "{left} of the old number is under the new one");
    for step in 27..32 {
        let key = set(step as f32 * 0.02)?.0;
        assert_eq!(key, second, "a held key swaps the number");
    }
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(set(0.70)?.0, first, "the next single press rolls again");
    Ok(())
}

/// Volume up on a muted speaker: the word goes before the number comes, never one on the other.
#[test]
fn the_word_mute_never_lies_under_the_number() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(&crate::look::Settings::default(), 0x182233);
    let mut hud = Hud::new(&ui, look)?;
    let live = Motion {
        preset: glass_ui::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let muted = Level {
        kind: Kind::Volume,
        value: 0.04,
        flag: true,
    };
    let on = Level {
        flag: false,
        ..muted
    };
    for (from, to) in [(muted, on), (on, muted)] {
        hud.set(&ui, from, false, live)?;
        std::thread::sleep(Duration::from_millis(150));
        let was = value_key(from, hud.number);
        hud.set(&ui, to, false, live)?;
        let new = value_key(to, hud.number);
        assert_ne!(was, new);
        assert!(
            hud.host.layer(was).is_err(),
            "the old one is on its way out"
        );
        let now = hud.host.layer(new)?;
        assert_eq!(now.Children()?.Count()?, 1, "and nothing rolls over it");
    }
    Ok(())
}

/// Every key of the row changes in a roll, or the old row would hand its parts to the new one.
#[test]
fn another_control_rolls_in_under_keys_of_its_own() -> Result<()> {
    fn keys(n: &Node, out: &mut Vec<usize>) {
        out.extend(n.key());
        n.children().iter().for_each(|c| keys(c, out));
    }
    let ui = Ui::new_proof()?;
    let look = Look::new(&crate::look::Settings::default(), 0x182233);
    let at = |kind, value| Level {
        kind,
        value,
        flag: false,
    };
    let kinds = [
        Kind::Volume,
        Kind::Brightness,
        Kind::Mic,
        Kind::Keyboard,
        Kind::Charger,
        Kind::Mode,
    ];
    for kind in kinds {
        let (mut old, mut new) = (vec![], vec![]);
        for (base, out) in [(0, &mut old), (TURN, &mut new)] {
            let level = at(kind, 0.5);
            keys(
                &face_at(&ui, &look, level, Some("Speakers"), [base, 0])?,
                out,
            );
        }
        old.retain(|k| new.contains(k));
        assert_eq!(old, [ROOT], "{kind:?} shares keys");
    }
    let live = Motion {
        preset: glass_ui::Preset::Snappy,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // Through `Hud::set`: volume, brightness, volume, one right after the other.
    let mut hud = Hud::new(&ui, look)?;
    hud.roll = true;
    hud.set(&ui, at(Kind::Volume, 0.5), false, live)?;
    assert_eq!(hud.turns, 0, "the first one has nothing to roll away");
    let steps = [Kind::Brightness, Kind::Volume, Kind::Mic, Kind::Volume];
    for (i, kind) in steps.into_iter().enumerate() {
        let old = hud.host.layer(ROW + i * TURN)?.clone();
        hud.set(&ui, at(kind, 0.5), false, live)?;
        assert_eq!(hud.turns, i + 1);
        assert!(hud.host.layer(ROW + i * TURN).is_err());
        let row = hud.host.layer(ROW + (i + 1) * TURN)?;
        for v in [&old, row] {
            assert_eq!(v.Scale()?, Vector3::new(1., 1., 1.), "keyframes only");
            assert!(
                v.TryGetAnimationController(windows::core::h!("Scale.Y"))
                    .is_ok(),
                "roll {i}: a row does not squash"
            );
            assert!(
                v.TryGetAnimationController(windows::core::h!("Scale"))
                    .is_err(),
                "roll {i}: the engine's exit took the squash"
            );
        }
    }
    // The same control never rolls, nor with its switch off; "instant" swaps as before.
    hud.set(&ui, at(Kind::Volume, 0.7), false, live)?;
    let off = Motion {
        instant: true,
        ..live
    };
    hud.set(&ui, at(Kind::Mic, 0.7), false, off)?;
    hud.roll = false;
    hud.set(&ui, at(Kind::Brightness, 0.7), false, live)?;
    assert_eq!(hud.turns, steps.len());
    assert!(hud.host.layer(TRACK_KEY + steps.len() * TURN).is_ok());
    // Reduce motion: a crossfade, nothing squashes.
    hud.roll = true;
    let still = Motion { fade: true, ..live };
    hud.set(&ui, at(Kind::Volume, 0.7), false, still)?;
    let row = hud.host.layer(ROW + hud.turns * TURN)?;
    assert!(
        row.TryGetAnimationController(windows::core::h!("Scale.Y"))
            .is_err()
    );
    Ok(())
}
