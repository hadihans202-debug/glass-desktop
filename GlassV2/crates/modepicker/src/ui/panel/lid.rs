//! The lid light's pages: every moment with what it shows and a Try button, and one moment's
//! choices.
use super::*;
use crate::lid::{BRIGHT, FULL, Host, Look, MOMENTS, Moment, NAMES, PAUSES, bar, chosen, usual};

/// The small strip's keys, a block for each moment, past every page's.
const STRIPS: usize = 99_000;
const TILE: u32 = 36;
const SPACE: u32 = 8;
const SEG: u32 = 32;

/// What was chosen for a moment, and what it shows with "No change".
fn looks(m: &Model, i: usize) -> (Option<Look>, Option<Look>) {
    let on = m.more.lid.host.as_ref().is_some_and(Host::on);
    (chosen(&m.more.settings, i), usual(i, on))
}
/// A look's pattern by name.
fn pattern(l: Look) -> &'static str {
    match l {
        Look::Off => "Off",
        Look::Show { pattern, .. } => NAMES[usize::from(pattern)],
        Look::Bar { .. } => "Fills up",
    }
}
/// The strip fills up for this moment right now: the row says how far, in words and as the strip.
fn fills(m: &Model, i: usize, r: &mut Row) {
    let lid = &m.more.lid;
    let Some(level) = lid.level.filter(|_| lid.now == Some(i)) else {
        return;
    };
    let percent = match MOMENTS[i].moment {
        Moment::Charging => m.percent(),
        _ => None,
    };
    let percent = percent.unwrap_or((u32::from(level) * 100 / u32::from(FULL)) as u8);
    r.desc = format!("Fills up{DOT}{percent}%");
    r.strip = Some((STRIPS + 16 * i, level));
}

/// Why nothing of ours shows, or why Try would do nothing.
fn why(m: &Model) -> Option<&'static str> {
    (m.status.game.then_some("Not during a game")).or_else(|| m.more.lid_note(m.ac()))
}

pub(super) fn page(m: &Model) -> Page {
    let master = crate::extras::ALERTS
        .iter()
        .position(|s| s.key == "slash")
        .unwrap_or(0);
    let (on, note) = (
        m.more.settings.feature("slash"),
        why(m).unwrap_or("Follows the moments below"),
    );
    let mut all = row('\u{e706}', "Lid light", note).act(Act::Setting(View::Alerts, master, 0));
    all.estimate = Some(if on { "On" } else { "Off" }.into());
    let mut rows = vec![all];
    for (i, w) in MOMENTS.iter().enumerate() {
        let (own, usual) = looks(m, i);
        let host = m.more.lid.host.as_ref();
        let hides = host.and_then(|h| h.hides(w.moment));
        let desc = match (own, usual, hides) {
            (Some(_), _, Some(why)) | (_, Some(_), Some(why)) => why.to_owned(),
            (Some(l), ..) => l.words(),
            (None, Some(l), None) => format!("No change{DOT}shows {}", pattern(l)),
            (None, None, _) => "No change".into(),
        };
        let mut r = row(w.glyph, w.title, desc).act(Act::LidOpen(i));
        r.current = m.more.lid.now == Some(i);
        r.tag = Some("Now");
        r.tries = own.or(usual).map(|_| ("Try", Act::LidTry(i)));
        fills(m, i, &mut r);
        rows.push(r);
    }
    let foot = "The light is on the back of the lid: use a mirror while it is open";
    simple("HARDWARE", "Lid light", rows, foot)
}

/// Equal cells with one pill that slides to the picked one.
fn segments(
    c: &mut Canvas,
    y: u32,
    title: &'static str,
    names: &[&str],
    sel: usize,
    act: impl Fn(usize) -> Act,
) -> Result<u32> {
    let t = c.t;
    c.text(PAD + 4, y, INNER - 8, title, MENU_BOLD, t.text)?;
    let y = y + 22;
    let w = INNER / names.len() as u32;
    c.rect(PAD, y, w * names.len() as u32, SEG, t.card_on, 10.)?;
    let pill = c.drop_pill([PAD + sel as u32 * w + 2, y + 2, w - 4, SEG - 4], 8.)?;
    for (i, name) in names.iter().enumerate() {
        let (id, r) = (c.key(), [PAD + i as u32 * w, y, w, SEG]);
        let over = if i == sel { 0 } else { faint(t) };
        c.hover_rect(id, [r[0] + 2, y + 2, w - 4, SEG - 4], 0, over, 8.)?;
        let ink = if i == sel { t.text } else { t.muted };
        c.text_center(r, name, MENU_BOLD, ink)?;
        if i == sel {
            c.marks.drops.push((pill, title, c.last_key()));
        }
        c.hit(id, r, act(i), &format!("{title}: {name}"), Role::Button)?;
    }
    Ok(y + SEG + GAP)
}

/// One moment: no change, off or a pattern; how bright; how long it waits between two runs.
pub(super) fn pick_page(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let at = m.more.lid.pick.min(MOMENTS.len() - 1);
    let w = &MOMENTS[at];
    let (look, usual) = looks(m, at);
    let mut y = page_head(c, "LID LIGHT", w.title)?;
    let rest = match (usual, w.moment) {
        (Some(l), _) => format!("shows {}, as long as G-Helper's light is on", pattern(l)),
        (None, Moment::Normal) => "as G-Helper has it".into(),
        (None, _) => "the light stays as it is".into(),
    };
    let about = format!("{} No change: {rest}.", w.when);
    y += c.paragraph(PAD + 4, y, INNER - 8, &about, ROW_DESC, t.muted)? + GAP;
    // More or fewer lines above move no tile's key.
    c.section(50);
    let (brightness, pause) = match look {
        Some(Look::Show {
            brightness, pause, ..
        }) => (brightness, pause),
        Some(Look::Bar { brightness, .. }) => (brightness, 0),
        _ => (3, 0),
    };
    let show = |pattern: usize| Look::Show {
        pattern: pattern as u8,
        brightness,
        pause,
    };
    let cells: Vec<(&str, Option<Look>)> = [("No change", None), ("Off", Some(Look::Off))]
        .into_iter()
        .chain((w.moment.fills()).then(|| ("Fills up", Some(bar(brightness)))))
        .chain(NAMES.iter().enumerate().map(|(i, n)| (*n, Some(show(i)))))
        .collect();
    let cw = (INNER - 2 * SPACE) / 3;
    let place = |i: usize| {
        let (col, line) = (i as u32 % 3, i as u32 / 3);
        [
            PAD + col * (cw + SPACE),
            y + line * (TILE + SPACE),
            cw,
            TILE,
        ]
    };
    for i in 0..cells.len() {
        let [x, y, w, h] = place(i);
        c.rect(x, y, w, h, t.card_on, 12.)?;
    }
    // One pill, always this key: another choice slides it across. Its key comes before every
    // tile's `id`, or the tile under it takes it along as its own (`Canvas::hit`), and a pill
    // that changes parents flies in from another place, or not at all. All names have one ink
    // that reads on the pill and beside it, as in `segments`: nothing to swap on the way.
    let sel = cells.iter().position(|x| x.1 == look).unwrap_or(0);
    let [px, py, pw, ph] = place(sel);
    let pill = c.drop_pill([px, py, pw, ph], 12.)?;
    for (i, (name, l)) in cells.iter().enumerate() {
        let id = c.key();
        let over = if i == sel { 0 } else { faint(t) };
        c.hover_rect(id, place(i), 0, over, 12.)?;
        c.text_center(place(i), name, MENU_BOLD, t.text)?;
        if i == sel {
            c.marks.drops.push((pill, "look", c.last_key()));
        }
        let state = if i == sel { ", picked" } else { "" };
        c.hit(
            id,
            place(i),
            Act::LidSet(at, *l),
            &format!("{name}{state}"),
            Role::Button,
        )?;
    }
    y += cells.len().div_ceil(3) as u32 * (TILE + SPACE) + GAP - SPACE;
    if let Some(Look::Show { pattern, .. }) = look {
        let set = |brightness, pause| {
            Act::LidSet(
                at,
                Some(Look::Show {
                    pattern,
                    brightness,
                    pause,
                }),
            )
        };
        y = segments(
            c,
            y,
            "Brightness",
            &BRIGHT,
            usize::from(brightness) - 1,
            |i| set(i as u8 + 1, pause),
        )?;
        y = segments(
            c,
            y,
            "Wait between runs",
            &PAUSES,
            usize::from(pause),
            |i| set(brightness, i as u8),
        )?;
    }
    if let Some(Look::Bar { brightness, .. }) = look {
        // (It has no runs to wait between.)
        let on = usize::from(brightness) - 1;
        y = segments(c, y, "Brightness", &BRIGHT, on, |i| {
            Act::LidSet(at, Some(bar(i as u8 + 1)))
        })?;
    }
    c.section(300);
    if look.or(usual).is_some() {
        let mut r = row(
            '\u{e768}',
            "Try it",
            why(m).unwrap_or("For 3 seconds, then what is right for now"),
        )
        .act(Act::LidTry(at));
        r.current = m.more.lid.now == Some(at);
        r.tag = Some("Now");
        fills(m, at, &mut r);
        y += option_row(c, PAD, y, INNER, ROW_H, &r, false)? + GAP;
    }
    c.section(400);
    let host = m.more.lid.host.as_ref();
    let foot = host.and_then(|h| h.hides(w.moment)).unwrap_or("");
    page_foot(c, y - GAP, foot)
}

/// Every moment has its row with its own choice and Try; one with nothing to show has no Try.
#[test]
fn the_page_lists_every_moment_with_its_try() {
    let mut m = Model::new(Status::default(), Default::default(), 0, true);
    m.more.lid.host = Some(Host {
        present: true,
        base: Some(Look::Off),
        ..Host::default()
    });
    let game = crate::lid::Moment::Game as usize;
    let set = |m: &mut Model, v: &str| {
        let key = MOMENTS[game].key.to_owned();
        m.more.settings.values.insert(key, v.into());
    };
    set(&mut m, "Spectrum:1:3");
    let p = page(&m);
    assert_eq!(p.rows.len(), MOMENTS.len() + 1);
    let r = &p.rows[game + 1];
    assert_eq!(r.desc, "Spectrum · Low · waits 3 s");
    assert_eq!(r.act, Some(Act::LidOpen(game)));
    assert_eq!(p.rows.iter().filter(|r| r.tries.is_some()).count(), 1);
    assert_eq!(r.tries, Some(("Try", Act::LidTry(game))));
    assert!(p.rows[0].act.is_some() && p.rows[0].tries.is_none());
    m.more.settings.values.clear();
    assert_eq!(page(&m).rows[game + 1].desc, "No change");
    // Moments with a usual flash say which, while G-Helper's light is on.
    let plug = Moment::Plugged as usize + 1;
    assert_eq!(page(&m).rows[plug].desc, "No change");
    m.more.lid.host.as_mut().expect("a host").base = Some(Look::new(0));
    let p = page(&m);
    assert_eq!(p.rows[plug].desc, "No change · shows Loading");
    assert_eq!(p.rows[plug].tries, Some(("Try", Act::LidTry(plug - 1))));
}

/// "Fills up" is offered where there is a level, and the row says how far it is.
#[test]
fn a_bar_is_offered_where_it_can_fill_and_says_how_far() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut m = Model::new(Status::default(), Default::default(), 0, true);
    m.view = View::LidPick;
    m.more.lid.host = Some(Host {
        present: true,
        base: Some(Look::new(0)),
        ..Host::default()
    });
    let wait = "Wait between runs: 1 s";
    let said = |n: &glass_ui::Node, what: &str| {
        fn any(n: &glass_ui::Node, what: &str) -> bool {
            n.accessibility().is_some_and(|a| a.0 == what)
                || n.children().iter().any(|c| any(c, what))
        }
        any(n, what)
    };
    for (i, w) in MOMENTS.iter().enumerate() {
        m.more.lid.pick = i;
        let f = render(&ui, Theme::new(false), &m, None, 0)?;
        let offered = f.find(&Act::LidSet(i, Some(bar(3)))).is_some();
        assert_eq!(offered, w.moment.fills(), "{}", w.key);
    }
    let at = Moment::Loading as usize;
    m.more.lid.pick = at;
    let values = &mut m.more.settings.values;
    values.insert(MOMENTS[at].key.into(), "bar:2".into());
    let f = render(&ui, Theme::new(false), &m, None, 0)?;
    assert!(f.find(&Act::LidSet(at, Some(bar(1)))).is_some());
    assert!(!said(&f.tree, wait), "a bar has no runs");
    assert!(f.cut.is_empty() && f.outside.is_empty(), "{:?}", f.cut);
    (m.more.lid.now, m.more.lid.level) = (Some(at), Some(14));
    let p = page(&m);
    assert_eq!(p.rows[at + 1].desc, "Fills up · 50%");
    assert_eq!(p.rows.iter().filter(|r| r.strip.is_some()).count(), 1);
    // The strip's bars keep their keys as the level goes up, so they glide.
    m.view = View::Lid;
    let a = render(&ui, Theme::new(false), &m, None, 0)?.marks.glides;
    m.more.lid.level = Some(15);
    let b = render(&ui, Theme::new(false), &m, None, 0)?.marks.glides;
    assert_eq!(a.len(), 7);
    let moved: Vec<_> = a.iter().zip(&b).filter(|(a, b)| a != b).collect();
    assert_eq!(moved.len(), 1);
    assert_eq!((moved[0].0.0, moved[0].1.1), (moved[0].1.0, 0.75));
    Ok(())
}

/// The door is on Settings › Hardware, and only where the laptop has the light.
#[test]
fn the_page_is_offered_only_with_a_lid_light() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut m = Model::new(Status::default(), Default::default(), 0, true);
    m.view = View::Hardware;
    for (host, offered) in [
        (None, false),
        (Some(Host::default()), false),
        (
            Some(Host {
                present: true,
                ..Host::default()
            }),
            true,
        ),
    ] {
        m.more.lid.host = host;
        let f = render(&ui, Theme::new(false), &m, None, 0)?;
        assert_eq!(f.find(&Act::Open(View::Lid)).is_some(), offered);
    }
    Ok(())
}

/// A click on any pattern, brightness or wait stores just that.
#[test]
fn the_choices_offer_every_pattern() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut m = Model::new(Status::default(), Default::default(), 0, true);
    m.view = View::LidPick;
    m.more.lid.pick = 3;
    let look = |pattern, brightness, pause| {
        Some(Look::Show {
            pattern,
            brightness,
            pause,
        })
    };
    let has = |m: &Model, l| -> Result<bool> {
        let f = render(&ui, Theme::new(false), m, None, 0)?;
        Ok(f.find(&Act::LidSet(3, l)).is_some())
    };
    assert!(!has(&m, look(5, 1, 0))?, "no brightness without a pattern");
    m.more
        .settings
        .values
        .insert("lid_game".into(), "Flow:2:4".into());
    for i in 0..NAMES.len() as u8 {
        assert!(has(&m, look(i, 2, 4))?, "{i}");
    }
    assert!(has(&m, None)? && has(&m, Some(Look::Off))?);
    assert!(has(&m, look(5, 1, 4))? && has(&m, look(5, 2, 0))?);
    let f = render(&ui, Theme::new(false), &m, None, 0)?;
    assert!(f.find(&Act::LidTry(3)).is_some());
    Ok(())
}
