//! Shut Down on the Confirm page with a little laptop whose lid closes while the button is held.
//! The laptop is drawn by g14-model, which this crate does not depend on: the shell hands it in.
//! Nothing here shuts anything down: the caller passes the button on when it is time.
use crate::ui::Result;
use glass_ui::{Event, Node, Paint};
use std::sync::OnceLock;

/// The picture's box in DIP.
pub const SIZE: [u32; 2] = [96, 64];
/// The picture's key on the panel.
pub const KEY: usize = 976;

/// What the little laptop does (g14_model::lid::Lid).
pub trait HoldLid {
    fn press(&mut self, now: u64);
    /// The button came up on itself: a click closes the lid alone, a longer hold that ends early opens it.
    fn release(&mut self, now: u64);
    fn cancel(&mut self, now: u64);
    /// Closed: the time to act.
    fn shut(&self, now: u64) -> bool;
    fn moving(&self, now: u64) -> bool;
    fn picture(&self, now: u64, scale: f32) -> ([u32; 2], Vec<u8>);
}

pub type Maker = fn() -> Box<dyn HoldLid>;
static MAKER: OnceLock<Maker> = OnceLock::new();
/// The shell, once, on the laptop that is drawn.
pub fn set(make: Maker) {
    let _ = MAKER.set(make);
}
pub fn maker() -> Option<Maker> {
    MAKER.get().copied()
}

/// The lid on the page, and the button that holds it.
pub struct Held {
    pub id: usize,
    pub lid: Box<dyn HoldLid>,
}

/// An event of the Confirm page. `shuts`: its target is a button that shuts down. `on`: the pointer is still on the
/// held button. True: the event stays here and the button must not act yet.
pub fn input(
    held: &mut Option<Held>,
    make: Maker,
    event: &Event,
    shuts: bool,
    on: bool,
    now: u64,
) -> bool {
    match *event {
        Event::Press(id) | Event::Activate(id) if shuts => {
            // Another button starts again: what was held for the first must never run for it.
            if held.as_ref().is_some_and(|h| h.id != id) {
                *held = None;
            }
            let h = held.get_or_insert_with(|| Held { id, lid: make() });
            if matches!(event, Event::Activate(_)) {
                h.lid.release(now);
                return true;
            }
            h.lid.press(now);
        }
        Event::Drag(id, ..) if !on => {
            if let Some(h) = held.as_mut().filter(|h| h.id == id) {
                h.lid.cancel(now);
            }
        }
        Event::Release(_) | Event::Cancel | Event::Close => {
            if let Some(h) = held {
                h.lid.cancel(now);
            }
        }
        _ => {}
    }
    false
}

/// The button to pass on now, once.
pub fn due(held: &mut Option<Held>, now: u64) -> Option<usize> {
    held.as_ref()
        .filter(|h| h.lid.shut(now))
        .map(|h| h.id)
        .inspect(|_| *held = None)
}

pub fn picture(lid: &dyn HoldLid, now: u64, scale: f32) -> Result<Node> {
    let ([width, height], bgra) = lid.picture(now, scale);
    Ok(Node::leaf(
        SIZE[0],
        SIZE[1],
        Paint::Image {
            width,
            height,
            bgra: bgra.into(),
        },
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lid that closes in 600 ms; a release under 250 ms goes on alone.
    #[derive(Default)]
    struct Fake(Option<u64>);
    impl HoldLid for Fake {
        fn press(&mut self, now: u64) {
            self.0.get_or_insert(now);
        }
        fn release(&mut self, now: u64) {
            self.press(now);
            if self.0.is_some_and(|t| now - t >= 250 && now - t < 600) {
                self.0 = None;
            }
        }
        fn cancel(&mut self, _: u64) {
            self.0 = None;
        }
        fn shut(&self, now: u64) -> bool {
            self.0.is_some_and(|t| now - t >= 600)
        }
        fn moving(&self, _: u64) -> bool {
            self.0.is_some()
        }
        fn picture(&self, _: u64, _: f32) -> ([u32; 2], Vec<u8>) {
            ([1, 1], vec![0; 4])
        }
    }
    fn make() -> Box<dyn HoldLid> {
        Box::<Fake>::default()
    }

    #[test]
    fn only_a_click_or_a_full_hold_on_the_same_button_passes_on() {
        let mut held = None;
        // A click: stays here, then passes on once.
        assert!(!input(&mut held, make, &Event::Press(7), true, true, 0));
        assert!(input(&mut held, make, &Event::Activate(7), true, true, 100));
        assert_eq!(due(&mut held, 599), None);
        assert_eq!(due(&mut held, 600), Some(7));
        assert_eq!(due(&mut held, 9999), None);
        // Slid off: nothing, however long it waits.
        input(&mut held, make, &Event::Press(7), true, true, 1000);
        input(&mut held, make, &Event::Drag(7, 40, 0), true, false, 1100);
        assert_eq!(due(&mut held, 5000), None);
        // A drift that stays on the button goes on.
        input(&mut held, make, &Event::Press(7), true, true, 6000);
        input(&mut held, make, &Event::Drag(7, 2, 0), true, true, 6100);
        assert_eq!(due(&mut held, 6600), Some(7));
        // Held for the update, then "Shut down only" clicked: only that one passes.
        input(&mut held, make, &Event::Press(1), true, true, 7000);
        input(&mut held, make, &Event::Release(1), true, false, 7400);
        input(&mut held, make, &Event::Press(2), true, true, 7500);
        input(&mut held, make, &Event::Activate(2), true, true, 7600);
        assert_eq!(due(&mut held, 8200), Some(2));
        // Esc, and buttons that do not shut down.
        input(&mut held, make, &Event::Press(7), true, true, 9000);
        input(&mut held, make, &Event::Close, false, false, 9100);
        assert_eq!(due(&mut held, 9999), None);
        assert!(!input(
            &mut held,
            make,
            &Event::Activate(3),
            false,
            true,
            9999
        ));
    }
}
