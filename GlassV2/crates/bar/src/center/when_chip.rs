//! "Remind me Fri 18:00" on a message that names a coming day and time
//! (`glass_sys::said_time`): on its banner and on its card. A click keeps the message's number
//! and that time, never its words.
use super::*;
use glass_sys::{login_code, said_time};
use std::cell::{Cell, RefCell};

/// The chip's key is this + its card's, and that of its tick this + the chip's.
pub(super) const WHEN: usize = 1 << 47;
const TICK: usize = 1 << 46;
/// The same width before and after the click: nothing beside it moves.
const CHIP: u32 = 206;
thread_local! {
    static OFF: Cell<bool> = const { Cell::new(false) };
    /// The reminders as last saved: which chips say they are set.
    static ROWS: RefCell<Vec<(Id, i64)>> = const { RefCell::new(Vec::new()) };
}
/// message_time_chip: on unless it is switched off.
pub(super) fn switch(value: &str) {
    OFF.set(matches!(value, "0" | "off" | "false"));
}
pub(super) fn rows(rows: Vec<(Id, i64)>) {
    ROWS.set(rows);
}
/// A row for this message at exactly this time (negative once it was shown).
fn set(rows: &[(Id, i64)], id: Id, due: i64) -> bool {
    rows.iter()
        .any(|r| r.0 == id && r.1.saturating_abs() == due)
}
/// The time the message names, while it is still ahead, and its minute of the day. None for a
/// login code, a call, an alarm and Glass's own notes. (With previews off there are no words
/// left to read.)
fn found(n: &Card, at: i64) -> Option<(i64, u16)> {
    if OFF.get() || n.app.is_empty() || ringing(n) {
        return None;
    }
    let text = format!("{}\n{}", n.title, n.body);
    if login_code::find(&text).is_some() {
        return None;
    }
    let said = said_time::find(&text, n.id.1, glass_sys::dates::month_first())?;
    let due = said_time::due(n.id.1, said).filter(|due| *due > at)?;
    Some((due, said.minute as u16))
}
/// "18:00", "Tomorrow 18:00" or "Fri 18:00". `today`: local midnight, `weekday` its day
/// (0 Sunday).
fn when(due: i64, today: i64, weekday: u16, time: &str) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    // shortcut: 24 h days, as `cue::due_text`: a time within an hour of midnight can name the
    // wrong day across a clock change.
    match (due - today).div_euclid(86_400 * feed::SECOND) {
        0 => time.into(),
        1 => format!("Tomorrow {time}"),
        days => format!(
            "{} {time}",
            DAYS[(i64::from(weekday) + days).rem_euclid(7) as usize]
        ),
    }
}
/// The offer, with `when`'s words inside the sentence.
fn offer(said: &str) -> String {
    format!("Remind me {}", said.replacen("Tomorrow", "tomorrow", 1))
}
/// The chip for the card `id` that shows `n`.
pub(super) fn chip_for(ui: &Ui, n: &Card, id: usize) -> Result<Option<Node>> {
    let Some((due, minute)) = found(n, feed::now()) else {
        return Ok(None);
    };
    let time = glass_sys::widget_data::clock_text(minute / 60, minute % 60, preview::clock_24h());
    let said = when(due, feed::today(), preview::time().wDayOfWeek, &time);
    let key = WHEN + id;
    let done = ROWS.with_borrow(|rows| set(rows, n.id, due));
    // As `remind`: sixteen still waiting (none shown, none this message's) takes no more.
    let full =
        ROWS.with_borrow(|rows| rows.len() >= 16 && rows.iter().all(|r| r.1 > 0 && r.0 != n.id));
    let (node, name) = if done {
        let node = chip(ui, &said, CHIP, key, false)?;
        let tick = ui.symbol('\u{e73e}', 12., WHITE)?.keyed(TICK + key);
        // The words make room for the tick.
        let words = &node.children()[0];
        let left = CHIP.saturating_sub(12 + 6 + words.size().0) / 2;
        let parts = vec![
            (left, (28 - tick.size().1) / 2, tick),
            (left + 18, words.origin().1, words.clone()),
        ];
        (node.with_children(parts)?, "Remove the reminder")
    } else if full {
        let words = "16 reminders at most";
        (chip(ui, words, CHIP, key, false)?, words)
    } else {
        let node = chip(ui, &offer(&said), CHIP, key, false)?;
        (node, "Remind me then")
    };
    Ok(Some(node.accessible(name, Role::Button)))
}
/// A click: sets the reminder at the chip's time (moving one set for another time), or takes
/// it back. True when something was saved.
pub(super) fn press(
    center: &mut list::Center<'_>,
    o: &mut Options,
    n: &Card,
    at: i64,
    live: bool,
) -> bool {
    let Some((due, _)) = found(n, at) else {
        return false;
    };
    let remove = set(&o.later(), n.id, due);
    center.remind(o, n, (!remove).then_some(due), at, live)
}
/// After the new layout: the chip squashes and its tick swells in; the way back is a change of
/// words.
pub(super) fn answer(host: &mut Host, id: usize, m: Motion) -> Result<()> {
    code_chip::say(host, WHEN + id, TICK + WHEN + id, m)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A message that came now and names a time tomorrow.
    fn note(body: &str) -> Card {
        let mut n = sample_card(feed::now());
        let c = std::sync::Arc::make_mut(&mut n);
        (c.app, c.title, c.body) = ("Messages".into(), "Sam".into(), body.into());
        c.buttons.clear();
        n
    }
    fn find(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| find(c, key))
    }
    const SAID: &str = "Shall we meet tomorrow at 18:00?";
    #[test]
    fn the_day_reads_as_the_chip_says_it() {
        let day = 86_400 * feed::SECOND;
        let today = 100 * day;
        // A Friday.
        let at = |days: i64| when(today + days * day + day / 2, today, 5, "18:00");
        assert_eq!(at(0), "18:00");
        assert_eq!(at(1), "Tomorrow 18:00");
        assert_eq!(at(2), "Sun 18:00");
        assert_eq!(at(7), "Fri 18:00");
        assert_eq!(offer(&at(1)), "Remind me tomorrow 18:00");
        assert_eq!(offer("Tomorrow 6:00 PM"), "Remind me tomorrow 6:00 PM");
        assert_eq!(offer(&at(7)), "Remind me Fri 18:00");
        // The chip that is offered says it so.
        let source = include_str!("when_chip.rs");
        assert!(source.contains(concat!("chip(ui, &", "offer(&said)")));
    }
    #[test]
    fn only_a_coming_time_gets_the_chip_and_the_switch_takes_it_away() -> Result<()> {
        let ui = Ui::new_proof()?;
        let n = note(SAID);
        let has = |n: &Card, id: usize| -> Result<bool> {
            let tree = message(&ui, n, 340, id, false, false)?;
            Ok(find(&tree, WHEN + id).is_some())
        };
        rows(vec![]);
        for id in [10, 116] {
            assert!(has(&n, id)?);
            assert!(!has(&note("See you soon"), id)?);
            // A login code keeps the place for its own chip.
            assert!(!has(
                &note("Your code is 482913, valid until tomorrow at 18:00"),
                id
            )?);
        }
        let mut o = Options::default();
        for (value, on) in [("0", false), ("1", true), ("off", false), ("", true)] {
            o.values.insert("message_time_chip".into(), value.into());
            configure(&o, (0, 0));
            assert_eq!(has(&n, 10)?, on, "{value:?}");
        }
        assert!(kept("message_time_chip"), "the shared settings reach it");
        o.values.insert("notify_preview".into(), "never".into());
        let mut hidden = n.clone();
        o.protect(&mut hidden);
        assert!(!has(&hidden, 10)?);
        // Its time passed: the message that comes back has no chip, and a click does nothing.
        let (late, _) = found(&n, feed::now()).ok_or("a time")?;
        assert_eq!(found(&n, late), None);
        let mut center = list::Center::default();
        assert!(!press(&mut center, &mut o, &n, late, false));
        assert!(o.later().is_empty());
        Ok(())
    }
    #[test]
    fn a_click_sets_the_time_a_second_takes_it_back_and_one_width() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut o = Options::default();
        let mut center = list::Center::default();
        let n = note(SAID);
        let at = feed::now();
        let (due, minute) = found(&n, at).ok_or("a time")?;
        assert_eq!(minute, 18 * 60);
        // Set for another time by hand: the chip is offered, and a click moves the row.
        assert!(o.remind(n.id, Some(at + 600 * feed::SECOND), at, false));
        let tree = message(&ui, &n, 340, 116, false, false)?;
        let chip = find(&tree, WHEN + 116).ok_or("chip")?.size();
        assert!(find(&tree, TICK + WHEN + 116).is_none());
        assert!(press(&mut center, &mut o, &n, at, false));
        assert!(o.later() == [(n.id, due)]);
        assert_eq!(center.kept.len(), 1);
        let tree = message(&ui, &n, 340, 116, false, false)?;
        assert!(find(&tree, TICK + WHEN + 116).is_some(), "the tick");
        assert_eq!(find(&tree, WHEN + 116).ok_or("chip")?.size(), chip);
        assert!(press(&mut center, &mut o, &n, at, false));
        assert!(o.later().is_empty() && center.kept.is_empty());
        // Sixteen wait already: nothing is saved, so no tick.
        for i in 0..16 {
            assert!(o.remind(Id(i, at), Some(due), at, false));
        }
        assert!(!press(&mut center, &mut o, &n, at, false));
        let tree = message(&ui, &n, 340, 116, false, false)?;
        assert!(find(&tree, TICK + WHEN + 116).is_none());
        let said = find(&tree, WHEN + 116)
            .and_then(Node::accessibility)
            .map(|a| a.0);
        assert_eq!(said, Some("16 reminders at most"));
        // The longest words fit the chip.
        for words in [
            "Remind me tomorrow 12:00 PM",
            "Remind me Wed 12:00 PM",
            "Tomorrow 12:00 PM",
        ] {
            let label = ui.label(words, 12., 600, 1000, false, WHITE)?;
            assert!(label.size().0 <= CHIP - 10 - 18, "{words}");
        }
        rows(vec![]);
        Ok(())
    }
    #[test]
    fn nothing_of_the_words_is_written() {
        for source in [
            include_str!("when_chip.rs"),
            include_str!("../../../glass-sys/src/said_time.rs"),
        ] {
            let code = source.split("#[cfg(test)]").next().unwrap_or_default();
            for writes in [
                "std::fs",
                "File::",
                "println!",
                "eprintln!",
                "log::",
                "Settings",
            ] {
                assert!(!code.contains(writes), "{writes}");
            }
        }
    }
    /// Pictures of a click on the banner's chip and on the card's (`GLASS_PICTURES=<dir>`).
    #[test]
    fn the_chip_squashes_takes_the_tick_and_rests() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut o = Options::default();
        rows(vec![]);
        let n = note(SAID);
        let keep = |host: &Host, name: &str, at: u64| -> Result<()> {
            if let Ok(dir) = std::env::var("GLASS_PICTURES") {
                crate::preview::proof_shot(host, &Path::new(&dir).join(name), at)?;
            }
            Ok(())
        };
        let mut b = Banner::new(&ui, n.clone(), &o, 0, None)?;
        let key = WHEN + 10;
        assert!(b.surface.keys.contains(&key));
        keep(&b.surface.host, "when-banner-1.png", 700)?;
        let size = banner_tree(&ui, &n, false)?.size();
        // (A hidden one: without its scale it would open on the screen.)
        let mut c = list::Center::timing_fixture(200);
        c.sync(vec![n.clone()], false);
        c.show(&ui, &o)?;
        assert!(press(&mut c, &mut o, &n, feed::now(), false));
        b.rebuild(&ui, false, &o)?;
        answer(&mut b.surface.host, 10, o.motion("banner"))?;
        assert!(b.surface.host.layer(TICK + key).is_ok(), "the tick");
        for (i, at) in [40, 80, 600].into_iter().enumerate() {
            keep(&b.surface.host, &format!("when-banner-2-{i}.png"), at)?;
        }
        assert_eq!(banner_tree(&ui, &n, false)?.size(), size, "nothing moves");
        assert!(press(&mut c, &mut o, &n, feed::now(), false));
        b.rebuild(&ui, false, &o)?;
        assert!(b.surface.host.layer(TICK + key).is_err());

        let key = WHEN + 100 + n.id.0 as usize * 16;
        let source = feed::Source::start(true, || {});
        c.event(Event::Activate(key), &source, &mut o, false)?;
        assert_eq!(o.later().len(), 1);
        c.tick(&ui, &o)?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        assert!(host.layer(TICK + key).is_ok(), "the card's tick, at once");
        keep(host, "when-card.png", 700)?;
        rows(vec![]);
        Ok(())
    }
}
