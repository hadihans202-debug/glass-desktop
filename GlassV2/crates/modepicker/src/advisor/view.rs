//! The advisor in V1's look: the home row, the Suggestions, Ask and AI pages, and the cards.
//! Pages are panel `Page`s (rows that don't fit the screen are left out, so lists stay short).
use super::{Action, Board, Done, FEATURES, Feature, Mode, Tap, Waiting};
use crate::ui::card::{Card, choice, ok};
use crate::ui::panel::{Page, Row, row};
use crate::ui::{Act, DOT, Model, View};

const BACK: &str = "Esc to go back";

pub(super) fn tap(t: Tap) -> Act {
    Act::Ai(t)
}

/// Home's "Suggestions" row: how many wait and the newest.
pub fn home_row(m: &Model) -> Row {
    let b = &m.advice;
    let desc = match (b.waiting.first(), b.done.first()) {
        (Some(w), _) => format!("{}{DOT}{}", w.item.title, w.feature.title()),
        (None, Some(d)) => format!("Done: {}{DOT}tap to undo", d.title),
        _ if b.preview => format!("Preview{DOT}rules only, nothing changes"),
        _ if !b.ready => "Add an AI key in Optimise for suggestions".into(),
        _ => match b.settings.mode {
            Mode::Suggest => "Nothing to suggest right now".into(),
            Mode::Auto => "Fully auto: nothing to do right now".into(),
        },
    };
    Row {
        estimate: (!b.waiting.is_empty()).then(|| b.waiting.len().to_string()),
        ..row('\u{e82f}', "Suggestions", desc).go(View::Advice)
    }
}

fn mode_line(b: &Board) -> String {
    match (b.settings.mode, b.learn_left) {
        (Mode::Suggest, _) => "AI · SUGGEST".into(),
        (Mode::Auto, Some(d)) if d > 0 => format!(
            "AI · FULLY AUTO · LEARNING, {d} {} LEFT",
            if d == 1 { "DAY" } else { "DAYS" }
        ),
        (Mode::Auto, _) => "AI · FULLY AUTO".into(),
    }
}

/// Long text as rows of two short lines (V1 AddText), at most `max` rows.
fn text_rows(rows: &mut Vec<Row>, g: char, text: &str, max: usize) {
    // Each row: a title line (44 characters) and a smaller line (58); a sentence starts a row.
    let mut pairs: Vec<(String, String)> = Vec::new();
    for sentence in text.split_inclusive(". ") {
        let mut fresh = true;
        for word in sentence.split_whitespace() {
            let n = word.chars().count();
            match pairs.last_mut() {
                Some((t, d)) if !fresh && d.is_empty() && t.chars().count() + 1 + n <= 44 => {
                    t.push(' ');
                    t.push_str(word);
                }
                Some((_, d)) if !fresh && d.chars().count() + 1 + n <= 58 => {
                    if !d.is_empty() {
                        d.push(' ');
                    }
                    d.push_str(word);
                }
                _ => pairs.push((word.to_owned(), String::new())),
            }
            fresh = false;
        }
    }
    if pairs.len() > max {
        pairs.truncate(max);
        if let Some((t, d)) = pairs.last_mut() {
            if d.is_empty() { t } else { d }.push('…');
        }
    }
    for (t, d) in pairs {
        rows.push(row(g, t, d));
    }
}

fn page(overline: String, heading: &str, rows: Vec<Row>, footer: String) -> Page {
    Page {
        overline,
        heading: heading.into(),
        rows,
        footer,
        graph: false,
    }
}

pub fn page_for(m: &Model, v: View) -> Page {
    let b = &m.advice;
    match v {
        View::Ask => ask_page(b),
        View::Ai => settings_page(b),
        View::AiFeatures | View::AiFeatures2 => features_page(b, v == View::AiFeatures),
        View::AiShared => shared_page(),
        _ => suggestions_page(b),
    }
}

fn suggestions_page(b: &Board) -> Page {
    let mut rows: Vec<Row> = Vec::new();
    for w in &b.waiting {
        // The reason reads better than repeating the title.
        let what = if w.item.why.is_empty() {
            w.item.action.as_ref().map_or("Advice".into(), Action::verb)
        } else {
            w.item.why.clone()
        };
        let mut r = row(
            w.feature.glyph(),
            w.item.title.clone(),
            format!("{what}{DOT}{}", w.feature.title()),
        )
        .act(tap(Tap::Show(w.id)));
        // The tap opens its card: Do it and Not now, and for files or apps exactly what happens
        // (that card is the confirm).
        if w.item.action.is_some() {
            r.estimate = Some("Do it".into());
        }
        rows.push(r);
    }
    for d in b.done.iter().filter(|d| d.undo.is_some()).take(2) {
        rows.push(
            row(
                '\u{e7a7}',
                format!("Undo: {}", d.title),
                format!("Done by itself{DOT}{}", d.feature.title()),
            )
            .act(tap(Tap::Undo(d.id))),
        );
    }
    for (f, text, _) in b.notes.iter().take(2) {
        rows.push(row(f.glyph(), f.title(), text.clone()));
    }
    if rows.is_empty() {
        rows.push(row(
            '\u{e930}',
            "Nothing waiting",
            "Suggestions come after plugging in, games, heat and on their own",
        ));
    }
    rows.push(
        row(
            Feature::Ask.glyph(),
            "Ask ModePicker",
            "A question about this laptop, in your words",
        )
        .go(View::Ask),
    );
    rows.push(
        row(
            '\u{e713}',
            "AI settings",
            "Suggest or fully auto, features, daily limit",
        )
        .go(View::Ai),
    );
    page(
        mode_line(b),
        "Suggestions",
        rows,
        format!(
            "{} of {} AI requests today{DOT}{BACK}",
            b.used, b.settings.cap
        ),
    )
}

fn ask_page(b: &Board) -> Page {
    let q = b.question.trim();
    let mut rows = vec![row(
        Feature::Ask.glyph(),
        if q.is_empty() {
            "Type your question".to_owned()
        } else {
            format!("{q}▏")
        },
        if b.settings.on(Feature::Ask) {
            "Enter to ask · Backspace to fix"
        } else {
            "Ask ModePicker is off in AI settings"
        },
    )];
    if b.settings.on(Feature::Ask) && !q.is_empty() && !b.asking {
        rows.push(row('\u{e724}', "Ask", "Sends it with this laptop's facts").act(tap(Tap::Send)));
    }
    if b.asking {
        rows.push(row('\u{e895}', "Thinking…", "Up to 20 seconds"));
    }
    let mut foot = BACK.to_owned();
    if let Some(a) = &b.answer {
        if let Some(say) = &a.say {
            text_rows(&mut rows, '\u{e8bd}', say, 3);
        }
        for (i, it) in a.items.iter().enumerate() {
            let r = row(
                '\u{e73e}',
                it.title.clone(),
                match (&it.action, it.why.is_empty()) {
                    (Some(_), true) => "Tap to do it".to_owned(),
                    (Some(_), false) => format!("{}{DOT}tap to do it", it.why),
                    (None, _) => it.why.clone(),
                },
            );
            rows.push(if it.action.is_some() {
                r.act(tap(Tap::AskDo(i)))
            } else {
                r
            });
        }
        foot = match a.by {
            Some(by) => format!("Answered by {by}{DOT}{BACK}"),
            None => format!("ModePicker's own answer{DOT}{BACK}"),
        };
        rows.push(row('\u{e894}', "Clear", "Ask something else").act(tap(Tap::Clear)));
    }
    page("AI · ASK".into(), "Ask ModePicker", rows, foot)
}

fn settings_page(b: &Board) -> Page {
    let s = &b.settings;
    let learning = match b.learn_left {
        Some(d) if d > 0 => format!("Learning{DOT}{d} days of suggestions first"),
        Some(_) => "Does what you keep accepting".into(),
        None => "First week: suggests and learns".into(),
    };
    let on = FEATURES.iter().filter(|f| s.on(**f)).count();
    let rows = vec![
        row(
            '\u{e82f}',
            "Suggest",
            "Every suggestion waits for Do it or Not now",
        )
        .current(s.mode == Mode::Suggest)
        .act(tap(Tap::Mode(Mode::Suggest))),
        row(
            '\u{e945}',
            "Fully auto",
            format!("{learning}{DOT}risky things always ask"),
        )
        .current(s.mode == Mode::Auto)
        .act(tap(Tap::Mode(Mode::Auto))),
        row(
            '\u{e9d9}',
            format!("Features{DOT}{on} of 12 on"),
            "Turn each one on or off",
        )
        .go(View::AiFeatures),
        row(
            '\u{e9f5}',
            format!("Daily limit{DOT}{} requests", s.cap),
            format!("{} used today{DOT}tap to change", b.used),
        )
        .act(tap(Tap::Cap)),
        row(
            '\u{e72e}',
            "What's shared",
            "Exactly what goes to the cloud AI, and what never does",
        )
        .go(View::AiShared),
    ];
    page(
        mode_line(b),
        "AI settings",
        rows,
        format!("Every automatic change shows why, with Undo{DOT}{BACK}"),
    )
}

fn features_page(b: &Board, first: bool) -> Page {
    let half = if first {
        &FEATURES[..6]
    } else {
        &FEATURES[6..]
    };
    let mut rows: Vec<Row> = half
        .iter()
        .map(|f| {
            let on = b.settings.on(*f);
            Row {
                tag: Some("On"),
                ..row(
                    f.glyph(),
                    f.title(),
                    if on {
                        blurb(*f).to_owned()
                    } else {
                        format!("Off{DOT}{}", blurb(*f))
                    },
                )
                .current(on)
                .act(tap(Tap::Toggle(*f)))
            }
        })
        .collect();
    rows.push(if first {
        row(
            '\u{e76c}',
            "More features",
            "Wi-Fi, Ask, summary, startup, drivers, background",
        )
        .go(View::AiFeatures2)
    } else {
        row(
            '\u{e76b}',
            "Back to the first six",
            "Plan, drive, battery, heat, game, charge",
        )
        .go(View::AiFeatures)
    });
    page(
        format!(
            "AI · FEATURES{DOT}{}",
            if first { "1 OF 2" } else { "2 OF 2" }
        ),
        "Features",
        rows,
        BACK.into(),
    )
}

fn shared_page() -> Page {
    let rows = vec![
        row(
            '\u{e71d}',
            "Apps and how much they use",
            "Usage times, installed and startup programs",
        ),
        row(
            '\u{e8b7}',
            "File names, sizes and dates",
            "Downloads, Desktop, Documents, Videos, folder paths",
        ),
        row(
            '\u{e7f8}',
            "Laptop and Windows",
            "Model, specs, drivers, Windows version",
        ),
        row(
            '\u{e701}',
            "You and your networks",
            "Time zone, account name, Wi-Fi and Bluetooth names",
        ),
        row(
            '\u{e72e}',
            "Kept on this PC",
            "Window titles: document and chat names",
        ),
        row(
            '\u{e8f8}',
            "Never sent",
            "Passwords, keys, tokens, e-mails, serials, BitLocker, cards",
        ),
    ];
    page(
        "AI · PRIVACY".into(),
        "What's shared",
        rows,
        format!("Masked before every request{DOT}cloud AI only, no local models"),
    )
}

// ---- Cards (never shown over a game: ui::app holds them) ----

fn upper(f: Feature, by: Option<&str>) -> String {
    match by {
        Some(b) => format!("{}{DOT}{}", f.title().to_uppercase(), b.to_uppercase()),
        None => f.title().to_uppercase(),
    }
}

/// A suggestion: Do it (risky ones say exactly what) and Not now.
pub fn suggestion(w: &Waiting) -> Card {
    let risky = w.item.action.as_ref().is_some_and(|a| a.kind().risky());
    let ch = match &w.item.action {
        Some(a) => vec![
            choice(
                Some(w.feature.glyph()),
                a.verb(),
                w.item.why.clone(),
                tap(Tap::Do(w.id)),
            ),
            choice(None, "Not now", "Nothing changes", tap(Tap::NotNow(w.id))),
        ],
        None => vec![choice(
            None,
            "Got it",
            w.item.why.clone(),
            tap(Tap::NotNow(w.id)),
        )],
    };
    let mut c = Card::info(upper(w.feature, w.by), w.item.title.clone(), ch);
    if risky {
        let how = match &w.item.action {
            Some(Action::Recycle(_)) => "It goes to the Recycle Bin: you can restore it.",
            Some(Action::Move(_)) => "It moves to the From C folder on D:, same name.",
            _ => "You'll be asked once more before it closes.",
        };
        c.body = Some(format!("{}{DOT}{how}", w.item.why));
    }
    c.warn = risky;
    c.timeout_ms = 30_000;
    c.group = "advice";
    c
}

/// Fully auto did something: why, and one tap to undo it.
pub fn done(d: &Done) -> Card {
    let mut ch = Vec::new();
    if d.undo.is_some() {
        ch.push(choice(
            Some('\u{e7a7}'),
            "Undo",
            "Puts it back as it was",
            tap(Tap::Undo(d.id)),
        ));
    }
    ch.push(ok(d.why.clone()));
    let mut c = Card::info(
        format!("AUTO{DOT}{}", d.feature.title().to_uppercase()),
        d.title.clone(),
        ch,
    );
    c.body = Some(d.why.clone());
    c.timeout_ms = 20_000;
    c.group = "advice";
    c
}

/// What each feature does, on its on/off row.
fn blurb(f: Feature) -> &'static str {
    match f {
        Feature::Plan => "Power, GPU and charge for what you're doing",
        Feature::Drive => "What to recycle or move to D: when C: fills",
        Feature::Battery => "Longer battery from what's running now",
        Feature::Heat => "Why it's hot or loud, and what helps",
        Feature::Game => "Pauses syncing and updates before you play",
        Feature::Charge => "Charge limit from how you use the battery",
        Feature::Wifi => "Why the Wi-Fi is slow or drops",
        Feature::Ask => "Questions about this laptop, in your words",
        Feature::Summary => "Battery, modes and storage each evening",
        Feature::Startup => "Apps that slow down starting Windows",
        Feature::Drivers => "Official driver and update pages only",
        Feature::Background => "Apps using power in the background",
    }
}

/// An explanation (heat, Wi-Fi, summary) with nothing to tap.
pub fn note(f: Feature, text: &str, by: Option<&str>) -> Card {
    let first = text.split_inclusive(". ").next().unwrap_or(text);
    let rest = text[first.len()..].trim();
    let mut c = Card::info(upper(f, by), first.trim().to_owned(), vec![ok("Got it")]);
    c.body = (!rest.is_empty()).then(|| rest.to_owned());
    c.timeout_ms = 30_000;
    c.group = "advice";
    c
}

/// After a tap: done, or why not.
pub fn result(ok_: bool, what: &str, preview: bool) -> Card {
    let (title, line) = match (ok_, preview) {
        (_, true) => (
            "Not done".to_owned(),
            format!("Preview{DOT}nothing was changed"),
        ),
        (true, _) => (what.to_owned(), "Done".to_owned()),
        (false, _) => ("Not done".to_owned(), "Windows refused it".to_owned()),
    };
    let mut c = Card::info("AI", title, vec![ok(line)]);
    c.timeout_ms = 15_000;
    c.group = "advice";
    c
}
