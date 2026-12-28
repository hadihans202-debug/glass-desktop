//! Allow or Deny, under the island: an AI helper's command, shown whole. The card never takes
//! the keyboard, only a real click answers it, and the command stays in memory.
use super::activity_draw::{Hit, plate_of, wide_button, wrap};
use super::*;
use glass_sys::ai_ask::Ask;

pub(crate) const ALLOW: usize = 5400;
pub(crate) const DENY: usize = 5410;
/// The small x: the helper's own prompt takes it from here.
pub(crate) const LATER: usize = 5420;
const RING: usize = 5421;
const WORDS: usize = 5430;
const LINE: usize = 5440;
/// Wider than the other cards: a command is read whole.
const WIDTH: u32 = 460;
/// A command that needs more drawn lines gets no card.
const LINES: usize = 14;
/// The buttons are dead this long, so a click already on its way answers nothing.
pub(crate) const ARM_MS: u64 = 600;
/// As long as the server waits for an answer.
const WAIT_MS: u64 = 60_000;

/// The request on show.
pub(crate) struct Asking {
    pub(crate) ask: Ask,
    pub(crate) lines: Vec<String>,
    pub(crate) since: u64,
    /// Since when the card is on screen; None while something else is.
    pub(crate) shown: Option<u64>,
}
impl Asking {
    pub(crate) fn armed(&self, now: u64) -> bool {
        self.shown.is_some_and(|t| now >= t + ARM_MS)
    }
    /// What a click on `id` tells the server: None: nothing, the card stays. `by_hand` is
    /// `Input::take_by_hand` for that very click.
    pub(crate) fn answer(&self, id: usize, by_hand: bool, now: u64) -> Option<Option<bool>> {
        match id {
            // Leaving it to the helper allows nothing.
            LATER => Some(None),
            ALLOW | DENY if by_hand && self.armed(now) => Some(Some(id == ALLOW)),
            _ => None,
        }
    }
}

/// Every new line kept, long lines broken by characters, tabs shown, nothing cut. None: more
/// than [`LINES`].
pub(crate) fn lines(text: &str, columns: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for line in text.trim_end_matches('\n').split('\n') {
        // (The text is ASCII, so the arrow can only be a tab.)
        let shown: Vec<char> = line.replace('\t', "\u{2192}   ").chars().collect();
        if shown.is_empty() {
            out.push(String::new());
        }
        out.extend(shown.chunks(columns.max(1)).map(String::from_iter));
    }
    (out.len() <= LINES).then_some(out)
}

/// How many fixed-width characters fit on a line of the card.
pub(crate) fn columns(ui: &Ui) -> Result<usize> {
    let wide = ui.mono(&"0".repeat(40), 12., 2000, INK)?.size().0.max(1);
    Ok(((WIDTH - 40) * 40 / wide).saturating_sub(1) as usize)
}

pub(crate) fn card(ui: &Ui, s: &Settings, a: &Asking, armed: bool) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let tone = 0xffff9f0a;
    let (fill, ink, _) = album_plate(tone, light, true);
    let (left, right) = (30, 10 + WIDTH - 20);
    let mut c = Scene::new(rect(10, 10, WIDTH, 2000));
    let mut hits = Vec::new();
    let title = format!("{} wants to run", a.ask.from);
    let title = ui.label(&title, 14., 600, right - left - 40, false, ink)?;
    c.centered(rect(left, 28, title.size().0, 22), title.keyed(WORDS))?;
    let x = rect(right - 26, 26, 26, 26);
    c.centered(
        rect(x.x - 2, x.y - 2, 30, 30),
        Node::leaf(30, 30, Paint::Empty)?.keyed(RING),
    )?;
    let mut g = Scene::new(x);
    g.centered(x, glyph(ui, '\u{e711}', 10., ink)?.keyed(WORDS + 1))?;
    c.place(
        x.x,
        x.y,
        g.finish(
            shape(x, ink & 0xffffff | 26 << 24, 13., None)?
                .keyed(LATER)
                .accessible("Answer in the terminal", Role::Button),
        )?,
    )?;
    hits.push((LATER, [x.x, x.y, x.w, x.h]));
    let folder = format!("in {}", a.ask.folder);
    let folder = ui.label(&folder, 12., 400, right - left, false, quiet(ink, 180))?;
    c.place(left, 52, folder.keyed(WORDS + 2))?;
    let mut y = 80;
    for (i, line) in a.lines.iter().enumerate() {
        if !line.is_empty() {
            let n = ui.mono(line, 12., right - left, ink)?;
            c.place(left, y, n.keyed(LINE + i))?;
        }
        y += 17;
    }
    if !a.ask.risks.is_empty() {
        y += 8;
        let risks = a.ask.risks.join(" \u{b7} ");
        let warn = if light { 0xff8a5200 } else { tone };
        for (i, line) in wrap(ui, &risks, right - left, 3, warn)?.iter().enumerate() {
            let n = ui.label(line, 12., 600, right - left, false, warn)?;
            c.place(left, y, n.keyed(WORDS + 3 + i))?;
            y += 17;
        }
    }
    y += 14;
    let ink = if armed {
        ink
    } else {
        ink & 0xffffff | 0x66 << 24
    };
    let half = (right - left + 20 - 10) / 2;
    let allow = rect(left - 10, y, half, 40);
    let deny = rect(allow.end() + 10, y, half, 40);
    hits.push(wide_button(ui, &mut c, allow, ALLOW, "Allow once", ink)?);
    hits.push(wide_button(ui, &mut c, deny, DENY, "Deny", ink)?);
    Ok((plate_of(s, c, (WIDTH, y + 40 + 22), fill, tone)?, hits))
}

/// Its ring runs out on the compositor while the card waits.
pub(crate) fn ring(
    host: &glass_ui::Host,
    since: u64,
    now: u64,
    motion: glass_ui::Motion,
) -> Result<()> {
    let left = (since + WAIT_MS).saturating_sub(now);
    let ring = |progress, ms| glass_ui::Ring {
        progress,
        argb: 0xffff_9f0a,
        width: 2.,
        ms,
        curve: glass_ui::Curve::Linear,
    };
    host.ring(RING, ring(left as f32 / WAIT_MS as f32, 0.), motion)?;
    Ok(host.ring(RING, ring(0., left as f32), motion)?)
}

#[test]
fn a_command_keeps_its_lines_and_is_never_cut() {
    assert_eq!(lines("echo a\nrm x", 40).expect("two"), ["echo a", "rm x"]);
    let long = "w".repeat(500);
    let broken = lines(&long, 58).expect("nine lines");
    assert_eq!(broken.len(), 9);
    assert_eq!(broken.concat(), long);
    assert_eq!(
        lines("a\n\n\tb\n", 9).expect("kept"),
        ["a", "", "\u{2192}   b"]
    );
    assert!(lines(&"x\n".repeat(14), 40).is_some());
    assert!(lines(&"x\n".repeat(15), 40).is_none());
}

#[test]
fn only_a_real_click_after_a_moment_answers() {
    let asking = Asking {
        ask: Ask {
            tool: "Bash".into(),
            text: "rm x".into(),
            folder: "work".into(),
            from: "Claude Code".into(),
            risks: vec!["Deletes files"],
        },
        lines: vec!["rm x".into()],
        since: 0,
        shown: None,
    };
    assert_eq!(asking.answer(ALLOW, true, 5000), None, "not on screen yet");
    let asking = Asking {
        shown: Some(1000),
        ..asking
    };
    assert_eq!(asking.answer(ALLOW, true, 1599), None, "still dead");
    assert_eq!(asking.answer(ALLOW, false, 5000), None, "not a hand");
    assert_eq!(asking.answer(DENY, false, 5000), None);
    assert_eq!(asking.answer(ALLOW, true, 1600), Some(Some(true)));
    assert_eq!(asking.answer(DENY, true, 1600), Some(Some(false)));
    assert_eq!(asking.answer(LATER, false, 1000), Some(None));
    assert_eq!(asking.answer(WORDS, true, 5000), None, "beside the buttons");
}

#[test]
fn the_ask_card_holds_a_long_command() -> Result<()> {
    let ui = Ui::new_proof()?;
    let columns = columns(&ui)?;
    assert!(columns >= 40, "{columns}");
    let text = format!("cd C:/a/very/long/path\n{}", "x".repeat(600));
    let a = Asking {
        ask: Ask {
            tool: "Bash".into(),
            text: text.clone(),
            folder: "a-folder".into(),
            from: "Claude Code".into(),
            risks: vec!["Deletes files", "Uses the network"],
        },
        lines: lines(&text, columns).ok_or("fits")?,
        since: 0,
        shown: None,
    };
    for light in [false, true] {
        let mut s = Settings::default();
        if light {
            s.options.insert("bar_light".into(), "1".into());
        }
        for armed in [false, true] {
            let (card, hits) = card(&ui, &s, &a, armed)?;
            let ids: Vec<_> = hits.iter().map(|h| h.0).collect();
            assert_eq!(ids, [LATER, ALLOW, DENY]);
            let (w, h) = card.size();
            assert!(
                hits.iter()
                    .all(|(_, [x, y, bw, bh])| x + bw < w && y + bh < h)
            );
            let host = ui.host(glass_ui::Kind::Bar, &card, 200, false)?;
            assert!(host.layer(RING).is_ok() && host.layer(ALLOW).is_ok());
        }
    }
    Ok(())
}
