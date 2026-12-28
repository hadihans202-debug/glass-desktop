//! The little laptop beside Shut Down: its lid closes while the button is held and springs open when it is let go
//! early. Times are milliseconds on the caller's clock. It only draws and counts: what shuts down is the caller's.
use crate::{LID, View, frame, pixels};

/// The picture's box in DIP.
pub const SIZE: [u32; 2] = [96, 64];
/// From the press to the end, the glow's last fade included.
pub const HOLD_MS: u64 = 600;
/// A press shorter than this is a click, not a hold that was given up.
pub const CLICK_MS: u64 = 250;
/// The lid is down; the rest of the hold is the glow going out.
const DOWN_MS: f32 = 500.0;
const OPEN: f32 = 110.0;
/// The glow starts when the lid is this near.
const NEAR: f32 = 40.0;
const GLOW: [u8; 3] = [0xc4, 0xdc, 0xff];
/// The `bouncy` spring (response, damping) and when nothing of it can be seen any more.
const SPRING: (f32, f32) = (0.40, 0.72);
const SETTLED_MS: u64 = 700;

#[derive(Clone, Copy, Debug, Default)]
enum Phase {
    #[default]
    Rest,
    /// `alone`: a click, it goes on without the finger.
    Closing { alone: bool },
    /// `fade`: how much of the glow was left.
    Opening { fade: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Lid {
    phase: Phase,
    since: u64,
    /// Angle and speed (degrees per second) at `since`.
    from: f32,
    speed: f32,
}

impl Default for Lid {
    fn default() -> Self {
        Self {
            phase: Phase::Rest,
            since: 0,
            from: OPEN,
            speed: 0.0,
        }
    }
}

impl Lid {
    /// The button went down. Nothing when the lid is closing already: a double click is one click.
    pub fn press(&mut self, now: u64) {
        if !matches!(self.phase, Phase::Closing { .. }) {
            self.turn(Phase::Closing { alone: false }, now);
        }
    }

    /// The button came up on itself, where a click acts at once without the lid. A click (also Enter, which has no
    /// press) closes the lid by itself; a longer hold that ends early opens it again.
    pub fn release(&mut self, now: u64) {
        self.press(now);
        if let Phase::Closing {
            alone: alone @ false,
        } = &mut self.phase
        {
            if now.saturating_sub(self.since) < CLICK_MS {
                *alone = true;
            } else if !self.shut(now) {
                self.cancel(now);
            }
        }
    }

    /// Slid off, Escape, the menu went away, or a button that only takes a full hold was let go.
    pub fn cancel(&mut self, now: u64) {
        if matches!(self.phase, Phase::Closing { .. }) {
            self.turn(
                Phase::Opening {
                    fade: self.fade(now),
                },
                now,
            );
        }
    }

    /// Held (or clicked) to the end: the time to act.
    pub fn shut(&self, now: u64) -> bool {
        matches!(self.phase, Phase::Closing { .. }) && now.saturating_sub(self.since) >= HOLD_MS
    }

    /// Whether the next frame can differ. When false after an early release, put the picture away.
    pub fn moving(&self, now: u64) -> bool {
        match self.phase {
            Phase::Rest => false,
            Phase::Closing { .. } => true,
            Phase::Opening { .. } => now.saturating_sub(self.since) < SETTLED_MS,
        }
    }

    /// From where it is and as fast as it goes now.
    fn turn(&mut self, phase: Phase, now: u64) {
        (self.from, self.speed) = self.angle(now);
        (self.phase, self.since) = (phase, now);
    }

    /// Degrees and degrees per second.
    fn angle(&self, now: u64) -> (f32, f32) {
        let ms = now.saturating_sub(self.since) as f32;
        match self.phase {
            Phase::Rest => (OPEN, 0.0),
            Phase::Closing { .. } => {
                // A cubic from the angle and speed it had to closed and still.
                let (t, span) = ((ms / DOWN_MS).min(1.0), DOWN_MS / 1000.0);
                let left = 1.0 - t;
                let angle = left * left * (self.from * (1.0 + 2.0 * t) + self.speed * span * t);
                let speed = left * (self.speed * (1.0 - 3.0 * t) - 6.0 * t * self.from / span);
                (angle.max(LID.0), speed)
            }
            Phase::Opening { .. } => {
                let (response, damping) = SPRING;
                let rate = std::f32::consts::TAU / response;
                let (drag, swing) = (rate * damping, rate * (1.0 - damping * damping).sqrt());
                let t = ms / 1000.0;
                let (sin, cos) = (swing * t).sin_cos();
                let away = self.from - OPEN;
                let fade = (-drag * t).exp();
                let turn = (self.speed + drag * away) / swing;
                (
                    OPEN + fade * (away * cos + turn * sin),
                    fade * (self.speed * cos - (drag * turn + swing * away) * sin),
                )
            }
        }
    }

    fn fade(&self, now: u64) -> f32 {
        let ms = now.saturating_sub(self.since) as f32;
        match self.phase {
            Phase::Rest => 0.0,
            Phase::Closing { .. } => {
                1.0 - ((ms - DOWN_MS) / (HOLD_MS as f32 - DOWN_MS)).clamp(0.0, 1.0)
            }
            Phase::Opening { fade } => fade,
        }
    }

    /// Its size in pixels at `scale` pixels per DIP, and premultiplied BGRA.
    pub fn picture(&self, now: u64, scale: f32) -> ([u32; 2], Vec<u8>) {
        let size = SIZE.map(|v| (v as f32 * scale).round() as u32);
        let lid = self.angle(now).0;
        let [width, height] = size.map(|v| v as f32);
        let shown = frame(&View {
            yaw: 24.0,
            pitch: 17.0,
            lid,
            zoom: 1.6,
            width,
            height,
        });
        let shapes: Vec<_> = shown
            .polys
            .iter()
            .map(|poly| (shown.points(poly), poly.colour))
            .collect();
        let box_ = size.map(|v| v as usize);
        let mut out = pixels::raster(box_, &shapes, 2);
        let glow = (1.0 - lid / NEAR).clamp(0.0, 1.0) * self.fade(now);
        if glow > 0.0 {
            let at = [width * 0.5, height * 0.67];
            pixels::light(&mut out, box_, at, height * 0.32, GLOW, 0.8 * glow);
        }
        (size, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn degrees(lid: &Lid, now: u64) -> f32 {
        lid.angle(now).0
    }

    #[test]
    fn a_full_hold_closes_it_and_only_then_is_it_time() {
        let mut lid = Lid::default();
        assert!(!lid.moving(0) && !lid.shut(9999), "at rest");
        lid.press(1000);
        let mut last = degrees(&lid, 1000);
        assert_eq!(last, OPEN);
        for now in 1001..=1500 {
            let next = degrees(&lid, now);
            assert!(next <= last && !lid.shut(now), "{now}");
            last = next;
        }
        assert_eq!(degrees(&lid, 1500), 0.0, "down, and the glow goes out");
        assert!(lid.fade(1500) == 1.0 && lid.fade(1600) == 0.0);
        assert!(!lid.shut(1599) && lid.shut(1600));
    }

    #[test]
    fn let_go_early_it_springs_open_and_nothing_happens() {
        for held in [CLICK_MS, 400, 520, 599] {
            let mut lid = Lid::default();
            lid.press(0);
            let before = lid.angle(held);
            lid.release(held);
            let after = lid.angle(held);
            assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
            let high = (held..held + SETTLED_MS)
                .map(|now| degrees(&lid, now))
                .fold(0.0, f32::max);
            assert!(high > OPEN + 1.0 && high < LID.1, "it bounces: {high}");
            assert!((held..held + 5000).all(|now| !lid.shut(now)), "{held}");
            assert!(lid.moving(held + SETTLED_MS - 1) && !lid.moving(held + SETTLED_MS));
            assert!((degrees(&lid, held + SETTLED_MS) - OPEN).abs() < 0.1);
        }
    }

    #[test]
    fn a_click_or_enter_closes_it_all_the_way() {
        for pressed in [true, false] {
            let mut lid = Lid::default();
            let up = if pressed { CLICK_MS - 1 } else { 0 };
            if pressed {
                lid.press(0);
            }
            lid.release(up);
            // The second half of a double click changes nothing.
            lid.press(up + 40);
            lid.release(up + 300);
            assert!(!lid.shut(HOLD_MS - 1) && lid.shut(HOLD_MS), "{pressed}");
        }
        let mut lid = Lid::default();
        lid.release(0);
        lid.cancel(300);
        assert!(!lid.shut(5000), "Escape stops it");
    }

    #[test]
    fn a_new_press_goes_on_from_where_it_is() {
        let mut lid = Lid::default();
        lid.press(0);
        lid.cancel(400);
        let before = lid.angle(480);
        lid.press(480);
        assert_eq!(lid.angle(480), before);
        for now in 480..980 {
            let (a, b) = (lid.angle(now), lid.angle(now + 1));
            assert!((b.0 - a.0).abs() < 1.5, "no jump at {now}");
            // The speed is the angle's own.
            assert!((b.0 - a.0 - (a.1 + b.1) / 2000.0).abs() < 0.02, "{now}");
        }
        assert!(!lid.shut(1079) && lid.shut(1080), "a full hold again");
    }

    #[test]
    fn every_frame_is_a_new_picture_inside_its_box() {
        let mut lid = Lid::default();
        lid.press(0);
        let ([w, h], mut last) = lid.picture(0, 2.0);
        assert_eq!([w, h], [192, 128]);
        let clear = |px: &[u8]| {
            let alpha = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
            (0..w).all(|x| alpha(x, 0) == 0 && alpha(x, h - 1) == 0)
                && (0..h).all(|y| alpha(0, y) == 0 && alpha(w - 1, y) == 0)
        };
        assert!(clear(&last));
        for now in (16..=592).step_by(8) {
            let (_, next) = lid.picture(now, 2.0);
            assert!(next != last && clear(&next), "{now}");
            assert!(
                next.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[..3].iter().all(|c| *c <= p[3]))
            );
            last = next;
        }
        lid.cancel(450);
        for now in (450..450 + SETTLED_MS).step_by(8) {
            assert!(clear(&lid.picture(now, 2.0).1), "the bounce at {now}");
        }
    }
}
