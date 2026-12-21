//! The HUD: one 230 x 50 DIP glass pill at the top centre that updates in place, for
//! volume, brightness, the microphone, the keyboard light and the charger. Volume: the
//! speaker's waves and ripples at the fill's edge (owner's pick "waves"). Brightness: the bar
//! fills while the sun's rays spin and grow.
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

const SEG: usize = 40;
const FRAME: usize = 50;
/// The pill's rise (DIP). Its window has this much margin and no root clip, so the
/// rise is drawn instead of cut, with no clear strip in the tree (H-B1-1).
const RISE: u32 = 6;
/// Toast/HUD entrance (spec): rise 6 DIP and fade in, 200 ms ease-out.
const ENTER: glass_ui::Appear = glass_ui::Appear {
    ms: 200.,
    delay: 0.,
    offset: [0., RISE as f32],
    scale: 1.,
    curve: glass_ui::Curve::Out,
};
/// The window's tree: the pill (key 1) in a transparent root, so it moves on its own layer.
fn framed(face: Node) -> Result<Node> {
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
fn fill_x(value: f32, scale: f32) -> f32 {
    ((value - 1.) * TRACK as f32 * scale).round()
}
/// The glint rides inside the fill, so the same clip and spring determine its
/// position even during a reversal. No new clock, hit target or panel transform.
fn level_tip(width: u32, base: u32, key: usize, lit: bool) -> Result<Node> {
    let bar = rect(width, 6, base, 3.)?.keyed(key);
    if !lit {
        return Ok(bar);
    }
    let shine = if glass_core::luminance(base) > 0.32 {
        0xb02e76bd
    } else {
        0xc592d9ff
    };
    let bead = rect(8, 4, shine, 2.)?.keyed(60 + key).with_children(vec![(
        3,
        1,
        rect(4, 2, 0xdeffffff, 1.)?.keyed(120 + key),
    )])?;
    bar.with_children(vec![(width - 9, 1, bead)])
}
/// The pill. `device`: the output's short name for the caption (volume only).
pub fn face(ui: &Ui, look: &Look, level: Level, device: Option<&str>) -> Result<Node> {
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
            if look.light() { light } else { dark }
        } else if plugged {
            look.green()
        } else {
            ink
        };
        let glyph = ui.symbol(c, 20., tint)?.keyed(SPEAKER);
        let (x, y) = center(&glyph, 16, 0, ICON, H);
        row.push((x, y, glyph));
    } else {
        let mut sun = vec![(7, 7, rect(8, 8, ink, 4.)?.keyed(5))];
        for i in 0..8 {
            let ray = rect(2, 5, ink, 1.)?.keyed(RAY + i);
            sun.push((
                0,
                0,
                Node::leaf(ICON, ICON, Paint::Empty)?
                    .keyed(RAY_WRAP + i)
                    .with_children(vec![(10, 0, ray)])?,
            ));
        }
        let sun = Node::leaf(ICON, ICON, Paint::Empty)?
            .keyed(SUN)
            .with_children(sun)?;
        row.push((16, (H - ICON) / 2, sun));
    }
    // Bar row (16 DIP, track centred) over the caption; the block is centred in the pill.
    let top = 9;
    match level.kind {
        k if has_track(k) => {
            let fill = level_tip(TRACK, if plugged { look.green() } else { ink }, FILL, true)?;
            let track = rect(TRACK, 6, look.track(), 3.)?
                .keyed(TRACK_KEY)
                .with_children(vec![(0, 0, fill)])?;
            row.push((MID, top + 5, track));
            row.push((MID, top, Node::leaf(TRACK, 16, Paint::Empty)?.keyed(RIPPLE)));
        }
        // V1: the keyboard light as three segments (Off, Low, Med, High).
        Kind::Keyboard => {
            let lit = (level.value * 3.).round() as u32;
            for i in 0..3u32 {
                let argb = if i < lit { ink } else { look.track() };
                row.push((
                    MID + i * 40,
                    top + 5,
                    level_tip(38, argb, SEG + i as usize, i + 1 == lit)?,
                ));
            }
        }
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
            row.push((MID, ly, label.keyed(9)));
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
            row.push((x, gy, g.keyed(31)));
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
    row.push((x, cy, caption.keyed(30)));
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
            value.keyed(9),
        ));
    }
    let row = Node::leaf(W, H, Paint::Empty)?
        .keyed(ROW)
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
}
impl Parts {
    pub fn new(host: &Host, level: Level) -> Result<Self> {
        let s = host.scale();
        let mut rays = vec![];
        if !has_track(level.kind) {
            return Ok(Self { fill: None, rays });
        }
        let track = host.layer(TRACK_KEY)?;
        let c = track.Compositor()?;
        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.SetSize(Vector2::new(TRACK as f32 * s, 6. * s))?;
        geo.SetCornerRadius(Vector2::new(3. * s, 3. * s))?;
        track.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
        if level.kind == Kind::Brightness {
            let sun = host.layer(SUN)?;
            sun.SetCenterPoint(Vector3::new(11. * s, 11. * s, 0.))?;
            for i in 0..8 {
                let wrap = host.layer(RAY_WRAP + i)?;
                wrap.SetCenterPoint(Vector3::new(11. * s, 11. * s, 0.))?;
                wrap.SetRotationAngleInDegrees(45. * i as f32)?;
                let base = host.layer(RAY + i)?.Offset()?;
                rays.push((host.anchored(RAY + i, [0.5, 1.])?, [base.X, base.Y]));
            }
        }
        Ok(Self {
            fill: Some(host.anchored(FILL, [0., 0.])?),
            rays,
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
            spring(host.layer(TRACK_KEY)?, "Opacity", dim, motion)?;
        }
        if level.kind == Kind::Brightness {
            let grow = 0.4 + 0.6 * level.value;
            for (t, base) in &mut self.rays {
                t.target(*base, [1., grow], motion)?;
            }
            spring(
                host.layer(SUN)?,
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
        host.exclude_capture()?;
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
        }
        let before = self.shown;
        let kind_changed = before.is_none_or(|b| b.kind != level.kind);
        let tree = framed(face(ui, &self.look, level, self.device.as_deref())?)?;
        let same = before.filter(|b| b.kind == level.kind && !first);
        let glyph_changed = same.is_some_and(|b| icon(b) != icon(level));
        // The value text rolls to its new number (spec: digits roll).
        let value_changed = same.is_some_and(|b| b.value != level.value || b.flag != level.flag);
        if glyph_changed || value_changed {
            self.host.animate_tree(tree, motion)?;
            if glyph_changed {
                self.host.reveal(SPEAKER, false, motion)?;
            }
            if value_changed && self.host.layer(9).is_ok() {
                self.host.reveal(9, true, motion)?;
            }
        } else {
            self.host.set_tree(tree)?;
        }
        if kind_changed || first {
            self.parts = Parts::new(&self.host, level)?;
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
        if kind_changed && !first {
            self.host.seed(ROW, 1., 0.)?;
            self.host.anchored(ROW, [0.5, 0.5])?.opacity(1., motion)?;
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
            self.ripple = self.host.waves(RIPPLE, level.value, motion)?;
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
fn highlight_follows_the_clipped_fill_and_last_lit_segment() -> Result<()> {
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
            let segments: Vec<_> = tree.children()[0]
                .children()
                .iter()
                .filter(|n| n.size() == (38, 6))
                .collect();
            assert_eq!(segments.len(), 3);
            for (i, segment) in segments.iter().enumerate() {
                assert_eq!(!segment.children().is_empty(), lit == i + 1);
            }
        }
    }
    Ok(())
}
