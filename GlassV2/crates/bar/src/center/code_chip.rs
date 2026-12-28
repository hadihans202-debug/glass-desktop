//! "Copy 482913" on a message that holds a login code (`glass_sys::login_code`): on its banner
//! and on its card. The code is read from the shown text each time; only which message was
//! copied is kept, for as long as the chip says so.
use super::*;
use glass_sys::login_code;
use std::cell::Cell;

/// The chip's key is this + its card's, and that of its tick this + the chip's.
pub(super) const CODE: usize = 1 << 49;
const TICK: usize = 1 << 48;
/// The same width with every code and with "Copied": nothing beside it moves.
const CHIP: u32 = 128;
const SAID: Duration = Duration::from_millis(2500);
thread_local! {
    static OFF: Cell<bool> = const { Cell::new(false) };
    static COPIED: Cell<Option<(Id, Instant)>> = const { Cell::new(None) };
}
/// login_code_chip: on unless it is switched off.
pub(super) fn switch(value: &str) {
    OFF.set(matches!(value, "0" | "off" | "false"));
}
fn code(n: &Card) -> Option<String> {
    (!OFF.get())
        .then(|| login_code::find(&format!("{}\n{}", n.title, n.body)))
        .flatten()
}
fn copied(id: Id) -> bool {
    COPIED.get().is_some_and(|c| c.0 == id)
}
/// The chip for the card `id` that shows `n`.
pub(super) fn chip_for(ui: &Ui, n: &Card, id: usize) -> Result<Option<Node>> {
    let Some(code) = code(n) else {
        return Ok(None);
    };
    let key = CODE + id;
    let node = if copied(n.id) {
        let node = chip(ui, "Copied", CHIP, key, false)?;
        let tick = ui.symbol('\u{e73e}', 12., WHITE)?.keyed(TICK + key);
        // The word makes room for the tick.
        let word = &node.children()[0];
        let left = (CHIP - 12 - 6 - word.size().0) / 2;
        let parts = vec![
            (left, (28 - tick.size().1) / 2, tick),
            (left + 18, word.origin().1, word.clone()),
        ];
        node.with_children(parts)?
    } else {
        chip(ui, &format!("Copy {code}"), CHIP, key, false)?
    };
    Ok(Some(node.accessible("Copy the login code", Role::Button)))
}
/// A click: true when `put` took the code, and the chip has something new to say.
pub(super) fn press(n: &Card, put: impl Fn(&str) -> bool) -> bool {
    let done = code(n).is_some_and(|c| put(&c));
    if done {
        COPIED.set(Some((n.id, Instant::now() + SAID)));
    }
    done
}
/// How long "Copied" still stands.
pub(super) fn left() -> Option<Duration> {
    Some(COPIED.get()?.1.saturating_duration_since(Instant::now()))
}
/// The message whose chip offers its code again, once.
pub(super) fn over() -> Option<Id> {
    let id = COPIED.get()?.0;
    (left()? == Duration::ZERO).then(|| COPIED.set(None))?;
    Some(id)
}
/// After the new layout: "Copied" squashes the chip and its tick swells in; the way back is a
/// change of words.
pub(super) fn answer(host: &mut Host, id: usize, m: Motion) -> Result<()> {
    say(host, CODE + id, TICK + CODE + id, m)
}
/// A chip that has something new to say: its words cross over, and with a `tick` it squashes
/// and the tick swells in (the "Remind me" chip answers the same way).
pub(super) fn say(host: &mut Host, key: usize, tick: usize, m: Motion) -> Result<()> {
    // (It may stand in a closed deck, or its message has gone.)
    if host.layer(key).is_err() || m.instant {
        return Ok(());
    }
    host.reveal((1 << 54) + key, false, m)?;
    if host.layer(tick).is_ok() {
        host.squash(key, m)?;
        host.pop(tick, 0.3, Preset::Bouncy, m)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(title: &str, body: &str) -> Card {
        let mut n = sample_card(feed::now());
        let c = std::sync::Arc::make_mut(&mut n);
        (c.title, c.body) = (title.into(), body.into());
        c.buttons.clear();
        n
    }
    fn label(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| label(c, key))
    }
    #[test]
    fn only_a_message_with_a_code_gets_the_chip_and_the_switch_takes_it_away() -> Result<()> {
        let ui = Ui::new_proof()?;
        let with = note("Acme", "482913 is your verification code");
        let without = note("Acme", "Your order 482913 is on its way");
        for id in [10, 116] {
            let has = |n: &Card| -> Result<bool> {
                let tree = message(&ui, n, 340, id, false, false)?;
                Ok(label(&tree, CODE + id).is_some())
            };
            assert!(has(&with)? && !has(&without)?);
            let mut o = Options::default();
            for (value, on) in [("0", false), ("1", true), ("off", false), ("", true)] {
                o.values.insert("login_code_chip".into(), value.into());
                configure(&o, (0, 0));
                assert_eq!(has(&with)?, on, "{value:?}");
            }
        }
        assert!(kept("login_code_chip"), "the shared settings reach it");
        // The words go when message previews are off, and the code with them.
        let mut o = Options::default();
        o.values.insert("notify_preview".into(), "never".into());
        let mut hidden = with.clone();
        o.protect(&mut hidden);
        assert_eq!(code(&hidden), None);
        Ok(())
    }
    #[test]
    fn copied_is_said_only_when_it_was_and_then_offered_again() {
        let n = note("Acme", "Your code is 482913");
        assert!(!press(&n, |_| false), "another program holds the clipboard");
        assert!(!copied(n.id) && left().is_none() && over().is_none());
        assert!(!press(&note("Acme", "Hello"), |_| panic!(
            "nothing to copy"
        )));
        assert!(press(&n, |c| c == "482913"));
        assert!(copied(n.id) && left().is_some_and(|l| l <= SAID && l > SAID / 2));
        assert!(over().is_none(), "not yet");
        COPIED.set(Some((n.id, Instant::now())));
        assert!(over() == Some(n.id) && over().is_none(), "once");
        assert!(!copied(n.id));
    }
    /// Pictures of a click on the banner's chip and on the card's (`GLASS_PICTURES=<dir>`).
    #[test]
    fn the_chip_squashes_says_copied_and_rests() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut o = Options::default();
        let n = note("Acme", "482913 is your verification code. Do not share it.");
        let keep = |host: &Host, name: &str, at: u64| -> Result<()> {
            if let Ok(dir) = std::env::var("GLASS_PICTURES") {
                crate::preview::proof_shot(host, &Path::new(&dir).join(name), at)?;
            }
            Ok(())
        };
        let mut b = Banner::new(&ui, n.clone(), &o, 0, None)?;
        let key = CODE + 10;
        assert!(b.surface.keys.contains(&key));
        keep(&b.surface.host, "code-banner-1.png", 700)?;
        let size = banner_tree(&ui, &n, false)?.size();
        assert!(press(&n, |_| true));
        b.code(&ui, &o)?;
        assert!(b.surface.host.layer(TICK + key).is_ok(), "the tick");
        for (i, at) in [40, 60, 80, 120, 600].into_iter().enumerate() {
            keep(&b.surface.host, &format!("code-banner-2-{i}.png"), at)?;
        }
        assert_eq!(banner_tree(&ui, &n, false)?.size(), size, "nothing moves");
        COPIED.set(None);
        b.code(&ui, &o)?;
        assert!(b.surface.host.layer(TICK + key).is_err());

        // (A hidden one: without its scale it would open on the screen.)
        let mut c = list::Center::timing_fixture(200);
        c.sync(vec![n.clone()], false);
        c.show(&ui, &o)?;
        let key = CODE + 100 + n.id.0 as usize * 16;
        let source = feed::Source::start(true, || {});
        c.event(Event::Activate(key), &source, &mut o, false)?;
        assert!(copied(n.id));
        c.tick(&ui, &o)?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        assert!(host.layer(TICK + key).is_ok(), "the card's tick, at once");
        keep(host, "code-card.png", 700)?;
        COPIED.set(None);
        Ok(())
    }
}
