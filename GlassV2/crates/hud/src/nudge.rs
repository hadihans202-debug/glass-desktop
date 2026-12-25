//! "You're muted": the pop-up for talking in a call that is muted in its own app (the listening and
//! its rules: glass-sys muted_talk.rs). The pill's glass and motion, one row under the pill's
//! place so the two never lie on each other. "Mute off" switches the call's mute off, the x closes it for this call,
//! and it leaves by itself. It never takes the focus.
use crate::hud::{ENTER, H, RISE};
use crate::look::{Look, rect};
use glass_ui::{Appear, Done, Event, Host, Input, Kind, Motion, Node, Paint, Role, Ui};
use std::time::{Duration, Instant};
use windows::core::Result;

const LIFE: Duration = Duration::from_secs(6);
/// After the pointer leaves a button.
const LINGER: Duration = Duration::from_secs(3);
/// Under the pill's place.
const GAP: u32 = 8;
const ROOT: usize = 1;
pub const UNMUTE: usize = 2;
pub const CLOSE: usize = 3;
/// What takes clicks.
pub const KEYS: [usize; 2] = [UNMUTE, CLOSE];

/// `failed`: "Mute off" did not work; no button to press again, only where to do it.
fn face(ui: &Ui, look: &Look, failed: bool) -> Result<Node> {
    let (head, sub) = if failed {
        ("Couldn't unmute", "Use the call's own button")
    } else {
        ("You're muted", "The call can't hear you")
    };
    let glyph = ui.symbol('\u{ec54}', 20., look.red())?;
    let title = ui.label(head, 13., 600, 160, false, look.ink())?;
    let note = ui.label(sub, 11., 450, 160, false, look.muted_ink())?;
    let word = ui.label("Mute off", 12., 600, 90, false, look.ink())?;
    let cross = ui.symbol('\u{e711}', 9., look.ink())?;
    let mid = |outer: u32, inner: u32| outer.saturating_sub(inner) / 2;
    let button = |w, argb, key, name, inner: Node| -> Result<Node> {
        let (iw, ih) = inner.size();
        rect(w, 28, argb, 14.)?
            .keyed(key)
            .accessible(name, Role::Button)
            .with_children(vec![(mid(w, iw), mid(28, ih), inner)])
    };
    let wide = word.size().0 + 24;
    let unmute = button(wide, look.track(), UNMUTE, "Mute off", word)?;
    let close = button(28, 0, CLOSE, "Close", cross)?;
    let text = 50;
    let x = text + title.size().0.max(note.size().0) + 16;
    let wide = if failed { 0 } else { wide + 4 };
    let w = x + wide + 28 + 11;
    let (gw, gh) = glyph.size();
    let mut row = vec![
        (16 + mid(22, gw), mid(H, gh), glyph),
        (text, 9 + mid(16, title.size().1), title),
        (text, 27 + mid(15, note.size().1), note),
        (x + wide, 11, close),
    ];
    if !failed {
        row.insert(3, (x, 11, unmute));
    }
    let pill = look.glass(w, H, (H / 2) as f32, ROOT)?.with_children(row)?;
    Node::leaf(w, H, Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, pill)])
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer {
    Nothing,
    Unmute,
    Dismissed,
}
pub struct Nudge<'a> {
    pub host: Host<'a>,
    pub input: Input,
    until: Option<Instant>,
    closing: Option<Done>,
    motion: Motion,
}
impl<'a> Nudge<'a> {
    /// Made hidden; `show` brings it in.
    pub fn new(ui: &'a Ui, look: &Look, failed: bool, motion: Motion) -> Result<Self> {
        let d = glass_sys::preview::display();
        let s = d.percent as f32 / 100.;
        let px = |v: u32| (v as f32 * s).round() as i32;
        let (w, h) = face(ui, look, failed)?.size();
        let at = [
            (d.pixels - px(w)) / 2,
            d.preview_y(32) + px(2) + px(H + GAP),
        ];
        // One look at its place before the first frame: the tone, and the rim's picture.
        let look = look.worn(glass_ui::tone_at([at[0], at[1], px(w), px(h)], s));
        let mut host = ui.host(Kind::Bar, &face(ui, &look, failed)?, 0, false)?;
        host.clip_root(false)?;
        host.place(at, (H / 2) as f32, RISE as u16)?;
        Ok(Self {
            host,
            input: Input::default(),
            until: None,
            closing: None,
            motion,
        })
    }
    pub fn show(&mut self, now: Instant) -> Result<()> {
        if !self.motion.instant {
            self.host.seed(ROOT, 1., 0.)?;
            self.host.transition(ROOT, ENTER, false, self.motion)?;
        }
        self.until = Some(now + LIFE);
        self.host.show_inactive()
    }
    pub fn event(&mut self, event: Option<Event>, now: Instant) -> Result<Answer> {
        if self.closing.is_some() {
            return Ok(Answer::Nothing);
        }
        let answer = match event {
            Some(Event::Hover(over)) => {
                self.until = over.is_none().then_some(now + LINGER);
                return Ok(Answer::Nothing);
            }
            Some(Event::Activate(UNMUTE)) => Answer::Unmute,
            Some(Event::Activate(CLOSE)) => Answer::Dismissed,
            _ if self.until.is_some_and(|t| now >= t) => Answer::Nothing,
            _ => return Ok(Answer::Nothing),
        };
        self.away()?;
        Ok(answer)
    }
    /// Fades and shrinks a little, as the pill does.
    pub fn away(&mut self) -> Result<()> {
        if self.closing.is_some() {
            return Ok(());
        }
        self.until = None;
        let motion = self.motion;
        self.closing = Some(self.host.batched(|host| {
            let out = Appear {
                scale: 0.96,
                ..Appear::EXIT
            };
            host.transition(ROOT, out, true, motion)
        })?);
        Ok(())
    }
    /// The exit has landed: drop it.
    pub fn gone(&self) -> bool {
        self.closing.as_ref().is_some_and(Done::finished)
    }
    pub fn wait(&self, now: Instant) -> Duration {
        match (&self.closing, self.until) {
            (Some(done), _) => done.left(),
            (_, Some(t)) => t.saturating_duration_since(now),
            _ => Duration::from_secs(60),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LIVE: Motion = Motion {
        preset: glass_ui::Preset::Snappy,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    fn look() -> Look {
        Look::new(&crate::look::Settings::default(), 0x182233)
    }
    #[test]
    fn the_row_fits_without_touching() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tree = face(&ui, &look(), false)?;
        let pill = &tree.children()[0];
        let mut parts: Vec<_> = pill
            .children()
            .iter()
            .map(|n| {
                let ((x, y), (w, h)) = (n.origin(), n.size());
                assert!(y + h <= H && x + w <= tree.size().0);
                (x, x + w)
            })
            .collect();
        assert_eq!(parts.len(), 5);
        // The title and its note share one column.
        let note = parts.remove(2);
        parts[1].1 = parts[1].1.max(note.1);
        assert!(parts.windows(2).all(|p| p[0].1 < p[1].0), "{parts:?}");
        Ok(())
    }
    /// Hidden throughout. A no-activate window that takes clicks, and the front stays put.
    #[test]
    fn it_never_takes_the_front() -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let ui = Ui::new_proof()?;
        // SAFETY: a plain read of the front window.
        let front = unsafe { GetForegroundWindow() };
        let nudge = Nudge::new(&ui, &look(), false, LIVE)?;
        let h = nudge.host.hwnd();
        // SAFETY: reads of our own window and of the front.
        let (ex, seen, now) = unsafe {
            (
                GetWindowLongW(h, GWL_EXSTYLE) as u32,
                IsWindowVisible(h).as_bool(),
                GetForegroundWindow(),
            )
        };
        let want = WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        assert_eq!(ex & want, want);
        assert_eq!(ex & WS_EX_TRANSPARENT.0, 0, "its button takes clicks");
        assert!(!seen && front == now);
        Ok(())
    }
    #[test]
    fn its_buttons_answer_once_and_it_leaves_by_itself() -> Result<()> {
        let ui = Ui::new_proof()?;
        // The failure line has no button to press again.
        let mut failed = Nudge::new(&ui, &look(), true, LIVE)?;
        assert!(failed.host.layer(CLOSE).is_ok() && failed.host.layer(UNMUTE).is_err());
        failed.away()?;
        let now = Instant::now();
        for (key, answer) in [(UNMUTE, Answer::Unmute), (CLOSE, Answer::Dismissed)] {
            let mut n = Nudge::new(&ui, &look(), false, LIVE)?;
            n.until = Some(now + LIFE);
            assert_eq!(n.event(Some(Event::Press(key)), now)?, Answer::Nothing);
            assert!(n.closing.is_none());
            assert_eq!(n.event(Some(Event::Activate(key)), now)?, answer);
            assert!(n.closing.is_some(), "it goes");
            let again = n.event(Some(Event::Activate(key)), now)?;
            assert_eq!(again, Answer::Nothing, "a double click counts once");
        }
        let mut n = Nudge::new(&ui, &look(), false, LIVE)?;
        n.until = Some(now + LIFE);
        n.event(Some(Event::Hover(Some(UNMUTE))), now)?;
        n.event(None, now + LIFE * 2)?;
        assert!(n.closing.is_none(), "held under the pointer");
        n.event(Some(Event::Hover(None)), now + LIFE * 2)?;
        n.event(None, now + LIFE * 2 + LINGER)?;
        assert!(n.closing.is_some(), "timed out, and that is no dismissal");
        Ok(())
    }
}
