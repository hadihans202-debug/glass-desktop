//! Separate preview session. Only explicit live mode subscribes to Windows.
mod budget;
pub use budget::{budget, offscreen_frames};
mod code_chip;
mod cue;
mod gallery;
pub mod grid;
mod list;
pub mod reminders;
mod when_chip;
mod widgets;
use super::Result;
use glass_sys::{
    desktop::{self, Fullscreen, WindowEvents},
    notifications::{self as feed, Card, Id},
    preview,
};
use glass_ui::{
    Done, Event, Host, Input, Kind, Material, Motion, Node, Paint, Preset, Role, Tone, Ui,
};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::Path,
    time::{Duration, Instant},
};
type Parts = Vec<(u32, u32, Node)>;
const WHITE: u32 = 0xfffafbff;
const MUTED: u32 = 0xffdee2eb;
const BLUE: u32 = 0xff8acaff;
const WIDTH: u32 = 356;
fn rect(w: u32, h: u32, color: u32, r: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: color,
            radius: r,
            border: None,
        },
    )?
    .continuous(true))
}
thread_local! {static FINISH:std::cell::Cell<(u32,bool,u32)>=const{std::cell::Cell::new((0,false,0))};}
fn light() -> bool {
    glass_core::luminance(FINISH.get().2) > 0.32
}
fn ink(color: u32) -> u32 {
    if light() {
        match color {
            WHITE => 0xff151d2a,
            MUTED => 0xff333842,
            BLUE => crate::draw::legible(false, 0xff075cad, 0xff151d2a),
            _ => color,
        }
    } else {
        color
    }
}
/// Every plate drawn from here on is dark or light like this: each surface puts on its own
/// tone before it draws.
fn wear(tone: Tone) {
    let (wash, frosted, _) = FINISH.get();
    FINISH.set((wash, frosted, tone.ground()));
}
fn worn() -> Tone {
    if light() { Tone::Light } else { Tone::Dark }
}
/// The tone of a surface about to open at `at` (screen px), `size` DIP. Tests never look at
/// the screen.
fn look(at: [i32; 2], size: (u32, u32)) -> Tone {
    if cfg!(test) {
        return worn();
    }
    let percent = preview::display().percent;
    let px = |v: u32| (v * percent / 100) as i32;
    glass_ui::tone_at(
        [at[0], at[1], px(size.0), px(size.1)],
        percent as f32 / 100.,
    )
}
#[test]
fn a_bright_wash_does_not_force_white_notification_cards() {
    let was = FINISH.get();
    let mut o = Options::default();
    o.values.insert("glass_colour".into(), "wallpaper".into());
    for (tone, wash) in [(Tone::Dark, 0xfafafa), (Tone::Light, 0x101010)] {
        configure(&o, (wash, 0x808080));
        wear(tone);
        assert_eq!(worn(), tone);
        assert_eq!(FINISH.get().0, wash);
    }
    FINISH.set(was);
}
/// The glass's wash, and the tone of what opens where nothing can be seen.
fn current_finish() -> (u32, u32) {
    (preview::glass_tone(), Tone::windows().ground())
}
fn configure(o: &Options, (wallpaper, tone): (u32, u32)) {
    let wash = match o.get("glass_colour") {
        "wallpaper" => wallpaper,
        "permenu" => glass_core::glass_color("graphite"),
        key => glass_core::glass_color(key),
    };
    FINISH.set((wash, o.get("glass_material") == "frosted", tone));
    code_chip::switch(o.get("login_code_chip"));
    when_chip::switch(o.get("message_time_chip"));
    when_chip::rows(o.later());
}
fn glass(w: u32, h: u32, key: usize) -> Result<Node> {
    let (wash, frosted, tone) = FINISH.get();
    let tint = glass_core::glass_fill(wash, tone, frosted);
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: tint,
            radius: 22.,
            border: Some(0x75ffffff),
        },
    )?
    .keyed(key)
    .continuous(true)
    .material(Material {
        squircle: true,
        wash,
        frosted,
        active: true,
    })
    .transparent())
}
fn text(ui: &Ui, s: &str, n: f32, w: u32, color: u32) -> Result<Node> {
    Ok(ui.label(
        s,
        n,
        if color == WHITE { 600 } else { 450 },
        w,
        false,
        ink(color),
    )?)
}
fn chip(ui: &Ui, s: &str, w: u32, id: usize, on: bool) -> Result<Node> {
    let label =
        text(ui, s, 12., w - 10, if on { 0xffffffff } else { WHITE })?.keyed((1usize << 54) + id);
    let (a, b) = label.size();
    Ok(rect(
        w,
        28,
        if on {
            0xff1667c6
        } else if light() {
            0x18152336
        } else {
            thin(0x25ffffff)
        },
        14.,
    )?
    .keyed(id)
    .with_children(vec![((w - a) / 2, (28 - b) / 2, label)])?)
}
/// Wrapped text, at most `max` lines; a cut one ends in "…" (true: it was cut).
fn lines(
    ui: &Ui,
    s: &str,
    size: f32,
    width: u32,
    ink: u32,
    max: usize,
) -> Result<(Vec<Node>, bool)> {
    let mut out = Vec::new();
    let mut source = s.lines().peekable();
    while let Some(line) = source.next() {
        let mut rest = line.trim();
        while !rest.is_empty() {
            let ends: Vec<_> = rest
                .char_indices()
                .skip(1)
                .map(|(i, _)| i)
                .chain([rest.len()])
                .take(width as usize)
                .collect();
            let (mut lo, mut hi) = (0, ends.len());
            while lo + 1 < hi {
                let mid = (lo + hi) / 2;
                if text(ui, &rest[..ends[mid]], size, 8192, ink)?.size().0 <= width {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            let n = ends[lo];
            let mut end = n;
            if n < rest.len() {
                end = rest[..n]
                    .rfind(char::is_whitespace)
                    .filter(|x| *x > 0)
                    .unwrap_or(n);
            }
            let more = !rest[end..].trim().is_empty() || source.peek().is_some();
            if out.len() + 1 >= max && more {
                let mut cut = rest[..end].trim_end().to_owned();
                while text(ui, &format!("{cut}…"), size, 8192, ink)?.size().0 > width
                    && cut.pop().is_some()
                {}
                out.push(text(ui, &format!("{cut}…"), size, width, ink)?);
                return Ok((out, true));
            }
            out.push(text(ui, &rest[..end], size, width, ink)?);
            rest = rest[end..].trim_start();
        }
    }
    Ok((out, false))
}
fn ago(at: i64) -> String {
    if at < feed::today() {
        return if at >= feed::yesterday() {
            "Yesterday".into()
        } else {
            format!(
                "{}d",
                ((feed::today() - at) / (86400 * feed::SECOND) + 1).max(2)
            )
        };
    }
    let seconds = (feed::now() - at).max(0) / feed::SECOND;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),

        _ => format!("{}d", seconds / 86400),
    }
}
fn chat_card(n: &Card) -> bool {
    feed::actions::chat(&n.app) && !(n.body.is_empty() && n.title == "Notification")
}
/// A card, button or field laid on a glass plate: thinner as the glass clears.
fn thin(argb: u32) -> u32 {
    glass_ui::inner(argb, crate::draw::glass())
}
/// A card of the list, and the edges of the ones behind it.
fn card_fill() -> u32 {
    thin(if light() { 0xaaffffff } else { 0x24ffffff })
}
const CARD_RIM: u32 = 0x52ffffff;
#[test]
fn notification_glass_keeps_the_wallpaper_under_the_card() -> Result<()> {
    use glass_sys::tint;
    fn rects(n: &Node, out: &mut Vec<u32>) {
        if let Paint::Rect { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| rects(c, out));
    }
    let ui = Ui::new_proof()?;
    let card = sample_card(feed::now());
    let was = FINISH.get();
    for (tone, designed) in [(0xcccccc, 0xaaffffff), (0x182233, 0x24ffffff)] {
        FINISH.set((0, false, tone));
        for (g, want) in [(0, designed), (100, glass_ui::inner(designed, 100))] {
            tint::force_liquid(Some(g));
            let n = message(&ui, &card, INNER_TEST, 40, true, false)?;
            let mut all = vec![];
            rects(&n, &mut all);
            assert_eq!(all[0], want, "{tone:x} {g}");
            // Every pale tile on it (buttons, reply field) thins too; ones that mean
            // something (the accent button, the logo's shade) stay.
            let most = glass_ui::inner(designed.max(0x27ffffff), 100) >> 24;
            let pale = |v: &u32| v & 0xffffff == 0xffffff && v >> 24 < 0xf0;
            assert!(g == 0 || all.iter().filter(|v| pale(v)).all(|v| v >> 24 <= most));
        }
        // Reduce transparency: as designed.
        tint::force_liquid(Some(100));
        tint::force_switches(Some(tint::SOLID));
        let n = message(&ui, &card, INNER_TEST, 40, true, false)?;
        let mut all = vec![];
        rects(&n, &mut all);
        assert_eq!(all[0], designed);
        tint::force_switches(None);
        // A widget's own colour is what tells them apart: it thins, not away.
        assert_eq!(widgets::backdrop(3), glass_ui::inner(0xe312414b, 100));
        assert!(widgets::backdrop(3) >> 24 >= 0x59);
        tint::force_liquid(Some(0));
        assert_eq!(widgets::backdrop(3), 0xe312414b);
        assert_eq!(widgets::backdrop(1), 0x0016374e, "a clear one stays clear");
        tint::force_liquid(None);
    }
    FINISH.set(was);
    Ok(())
}
#[cfg(test)]
const INNER_TEST: u32 = WIDTH - 32;
/// A list card's "…" (pause this app's banners) and its "more" / "less", over the card's key.
/// They sit outside its 16 keys, which are all taken.
const DOTS: usize = 1 << 53;
const MORE: usize = 1 << 52;
/// Over the first card's key: an open group's "Show less" and its name. ("+2" is another chip in
/// another place: one never turns into the other.)
const LESS: usize = 1 << 51;
const GROUP: usize = 1 << 50;
/// Lines of a longest message, `open` in the list.
const FULL: usize = 150;
/// A sender's line in `width`: a long name is cut before its " · 2 updates", never the count.
fn fit_name(ui: &Ui, name: &str, width: u32) -> Result<String> {
    let fits = |s: &str| -> Result<bool> { Ok(text(ui, s, 12., 8192, WHITE)?.size().0 <= width) };
    let Some((head, count)) = name.rsplit_once(" · ") else {
        return Ok(name.into());
    };
    let (mut head, mut line) = (head.to_owned(), name.to_owned());
    while !fits(&line)? && head.pop().is_some() {
        line = format!("{}… · {count}", head.trim_end());
    }
    Ok(line)
}
#[test]
fn the_sender_line_uses_the_free_width_and_keeps_its_count() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut card = sample_card(feed::now());
    let line = |name: &str, card: &mut Card, id| -> Result<(u32, u32)> {
        std::sync::Arc::make_mut(card).name = name.into();
        let tree = message(&ui, card, WIDTH, id, false, false)?;
        let [x, _, w, _] = tree.rect_of(id + 8).ok_or("name")?;
        let [stamp, ..] = tree.rect_of(id + 11).ok_or("time")?;
        let whole = text(&ui, name, 12., 8192, WHITE)?.size().0;
        assert!(x + w < stamp, "clear of the time");
        Ok((w, whole))
    };
    for name in [
        "Windows PowerShell · 2 updates",
        "Windows PowerShell ISE (x86)",
    ] {
        let (w, whole) = line(name, &mut card, 10)?;
        assert!(w >= whole, "{w} of {whole}: all of it");
    }
    let long = format!("{} · 12 updates", "A very long sender name ".repeat(4));
    let taken = fit_name(&ui, &long, 200)?;
    assert!(taken.ends_with("… · 12 updates"));
    assert!(text(&ui, &taken, 12., 8192, WHITE)?.size().0 <= 200);
    line(&long, &mut card, 10)?;
    line(&long, &mut card, 100)?;
    Ok(())
}
/// Chat text without its markdown marks (`**bold**`, `_it_`, `# title`, `[name](link)`).
/// Only pairs round words: "2*3*4", "snake_case" and a "****" mask stay as they are.
fn plain(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains(['*', '_', '~', '`', '#', '[']) {
        return s.into();
    }
    let titles = |line: &str| {
        let rest = line.trim_start_matches('#');
        let depth = line.len() - rest.len();
        let title = (1..=6).contains(&depth) && rest.starts_with(' ');
        if title { rest.trim_start() } else { line }.to_owned()
    };
    let mut out = s.split('\n').map(titles).collect::<Vec<_>>().join("\n");
    let mut from = 0;
    while let Some(open) = out[from..].find('[').map(|i| i + from) {
        from = open + 1;
        if let Some(mid) = out[open..].find("](http").map(|i| i + open)
            && let Some(end) = out[mid..].find(')').map(|i| i + mid)
            && !out[open..end].contains('\n')
        {
            out.replace_range(mid..=end, "");
            out.remove(open);
            from = open;
        }
    }
    for mark in ["```", "**", "~~", "`", "*", "_"] {
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        // One mark of a longer run ("__init__") is no mark of its own.
        let run = |c: Option<char>| mark.len() == 1 && c.is_some_and(|c| mark.contains(c));
        let mut from = 0;
        while let Some(open) = out[from..].find(mark).map(|i| i + from) {
            let start = open + mark.len();
            from = start;
            let (before, after) = (out[..open].chars().next_back(), out[start..].chars().next());
            let block = mark == "```";
            if word(before) || run(before) || run(after) || space(after) && !block {
                continue;
            }
            let end = out[start..]
                .match_indices(mark)
                .map(|(i, _)| i + start)
                .find(|&i| {
                    let (last, next) = (
                        out[..i].chars().next_back(),
                        out[i + mark.len()..].chars().next(),
                    );
                    let inner = &out[start..i];
                    inner.contains(char::is_alphanumeric)
                        && (block || !inner.contains('\n') && !space(last))
                        && !(word(next) || run(last) || run(next))
                });
            if let Some(end) = end {
                out.replace_range(end..end + mark.len(), "");
                out.replace_range(open..start, "");
                from = open;
            }
        }
    }
    out.into()
}
#[test]
fn markdown_marks_are_not_shown() {
    for (raw, shown) in [
        ("The **last** one", "The last one"),
        ("***Both*** and ~~gone~~, `code`", "Both and gone, code"),
        ("*bold* and _slanted_!", "bold and slanted!"),
        ("## Title\n**a** b", "Title\na b"),
        ("See [the page](https://a.b/c_d) now", "See the page now"),
        ("```\nlet x\n```", "\nlet x\n"),
    ] {
        assert_eq!(plain(raw), shown);
    }
    for same in [
        "2*3*4 = 24, 5 * 3 * 2",
        "snake_case_name and __init__.py",
        "Card ****1234 and ****5678",
        "****",
        "#tag, *note",
        "[1] (see) é**",
        "nothing",
    ] {
        assert_eq!(plain(same), same);
    }
    let mut card = sample_card(0);
    std::sync::Arc::make_mut(&mut card).body = "a **b**".into();
    Options::default().protect(&mut card);
    assert_eq!(
        card.body, "a b",
        "every card passes here before it is shown"
    );
}
/// `open`: a list card shown in full.
fn message(ui: &Ui, n: &Card, w: u32, id: usize, hover: bool, open: bool) -> Result<Node> {
    message_least(ui, n, w, id, hover, open, 0)
}
/// `least`: at least this tall.
fn message_least(
    ui: &Ui,
    n: &Card,
    w: u32,
    id: usize,
    hover: bool,
    open: bool,
    least: u32,
) -> Result<Node> {
    // Room for the "…" is kept whether it shows or not, so nothing moves on hover.
    let dots = id != 10 && !n.app.is_empty();
    let aside = if dots { 30 } else { 0 };
    let logo = if let Some(i) = &n.icon {
        Node::leaf(
            20,
            20,
            Paint::Image {
                width: i.width,
                height: i.height,
                bgra: i.pixels.clone(),
            },
        )?
    } else {
        let k = (n.id.0 % 5) as usize;
        rect(
            20,
            20,
            [0xff337de4, 0xff9973e7, 0xff23846b, 0xffbd6836, 0xffb74778][k],
            6.,
        )?
        .with_children(vec![(
            4,
            4,
            ui.symbol(
                ['\u{e8bd}', '\u{e787}', '\u{eb9f}', '\u{e706}', '\u{e8b7}'][k],
                12.,
                WHITE,
            )?
            .keyed(id + 10),
        )])?
    };
    let mut parts: Parts = vec![(
        14,
        12,
        rect(20, 22, 0x650a1226, 6.)?
            .keyed(id + 9)
            .with_children(vec![(0, 0, logo), (0, 0, glass_ui::face_light(20, false)?)])?,
    )];
    let stamp = text(ui, &ago(n.id.1), 11., 68, MUTED)?;
    // Up to the time, where hovering leaves it (and a group's "+n" before it in the list).
    let taken = 42 + 8 + stamp.size().0 + 29 + 16 + aside + if id == 10 { 0 } else { 53 };
    let name = fit_name(ui, &n.name.replace(['\n', '\r'], " "), w - taken)?;
    parts.push((
        42,
        13,
        text(ui, &name, 12., w - taken, WHITE)?.keyed(id + 8),
    ));
    parts.push((
        w - 16 - aside - stamp.size().0 - if hover || id != 10 { 29 } else { 0 },
        14,
        stamp.keyed(id + 11),
    ));
    if hover {
        parts.push((w - 38, 7, chip(ui, "×", 26, id + 1, false)?));
        if dots {
            let more = chip(ui, "…", 26, DOTS + id, false)?;
            parts.push((w - 68, 7, more.accessible("Pause banners", Role::Button)));
        }
    }
    let mut y = 40;
    // A banner (id 10) holds 1 + 2 lines, a Notification Center card 2 + 3.
    let (heading, rows) = if id == 10 { (1, 2) } else { (2, 3) };
    let mut long = false;
    for (s, size, color, max) in [(&n.title, 15., WHITE, heading), (&n.body, 13., MUTED, rows)] {
        let (cut_to, was_cut) = lines(
            ui,
            s,
            size,
            if id != 10 && color == WHITE {
                w - 82
            } else {
                w - 32
            },
            color,
            if open { FULL } else { max },
        )?;
        long |= was_cut || cut_to.len() > max;
        for line in cut_to {
            let h = line.size().1;
            parts.push((16, y, line.keyed((1usize << 55) + id * 4096 + y as usize)));
            y += h + 2;
        }
    }
    // B19: a chip new on a standing banner waits until the card has grown to hold it.
    let late = |chip: Node| match id {
        10 => chip.entering(glass_ui::Appear {
            delay: 120.,
            ..glass_ui::Appear::ENTER
        }),
        _ => chip,
    };
    if let Some(code) = code_chip::chip_for(ui, n, id)? {
        parts.push((16, y + 6, late(code)));
        y += 34;
    } else if let Some(when) = when_chip::chip_for(ui, n, id)? {
        parts.push((16, y + 6, late(when)));
        y += 34;
    }
    if id != 10 && chat_card(n) {
        parts.push((16, y + 6, chip(ui, "Reply in app", 122, id + 2, false)?));
        y += 34;
    }
    if id != 10 && long {
        let (label, name) = if open {
            ("less", "Show less of the message")
        } else {
            ("more", "Show the whole message")
        };
        let more = chip(ui, label, 60, MORE + id, false)?.accessible(name, Role::Button);
        // Beside "Reply in app", or on a row of its own.
        if chat_card(n) {
            parts.push((w - 76, y - 28, more));
        } else {
            parts.push((16, y + 6, more));
            y += 34;
        }
    }
    // M13 (V1): a toast that takes a reply shows the field at once, no hover needed.
    let field = (id == 10)
        .then(|| n.buttons.iter().take(2).position(|b| b.input.is_some()))
        .flatten();
    if let Some(i) = field {
        parts.push((
            16,
            y + 6,
            rect(w - 32, 34, thin(0x27ffffff), 14.)?
                .keyed(id + 2 + i)
                .accessible(&n.buttons[i].label, Role::Button)
                .with_children(vec![(11, 8, text(ui, "Write a reply…", 13., 224, MUTED)?)])?,
        ));
        y += 40;
    }
    let chips = n.buttons.len() > usize::from(field.is_some());
    if id == 10 && (hover || ringing(n)) && chips {
        let more = n.buttons.len() > 2;
        let bw = if more { 130 } else { 154 };
        let mut x = 16;
        for (i, b) in n
            .buttons
            .iter()
            .take(2)
            .enumerate()
            .filter(|(i, _)| Some(*i) != field)
        {
            parts.push((x, y + 6, chip(ui, &b.label, bw, id + 2 + i, i == 0)?));
            x += bw + 8;
        }
        if more {
            parts.push((
                w - 56,
                y + 6,
                chip(ui, "…", 40, 14, false)?.accessible("More actions", Role::Button),
            ))
        }
        y += 34
    }
    Ok(Node::leaf(
        w,
        least.max(y + 14),
        Paint::Rect {
            argb: if id == 10 { 0x16ffffff } else { card_fill() },
            radius: 16.,
            border: Some(CARD_RIM),
        },
    )?
    .continuous(true)
    .keyed(id)
    // A card opens (or folds its deck) on click: a button, so it presses at 0.97.
    .accessible(
        if n.title.is_empty() {
            &n.name
        } else {
            &n.title
        },
        Role::Button,
    )
    .with_children(parts)?)
}
fn schedule(rule: &str, day: usize, min: u16) -> bool {
    let p: Vec<_> = rule.split('|').collect();
    if p.len() != 4 || p[0] != "1" || p[1].len() != 7 {
        return false;
    }
    let (Ok(a), Ok(b)) = (p[2].parse::<u16>(), p[3].parse::<u16>()) else {
        return false;
    };
    if a >= 1440 || b >= 1440 {
        return false;
    }
    let yesterday = a >= b && min < b;
    let index = (day + if yesterday { 6 } else { 0 }) % 7;
    p[1].as_bytes()[index] == b'1' && (yesterday || min >= a && (a >= b || min < b))
}
#[derive(Default)]
struct Options {
    modified: Option<(std::time::SystemTime, u64)>,
    values: BTreeMap<String, String>,
    games: Vec<String>,
    dnd: bool,
    /// Focus mode set from Control Center (work, gaming, sleep), from the same file as `dnd`.
    focus_mode: String,
    /// When that file last changed: the newer of it and the shared file (Settings) holds Focus.
    own_at: Option<std::time::SystemTime>,
}
/// Control Center's Focus (V1 Focus.Set): "dnd" is `dnd=1`, another mode `focus=<mode>`, "" off.
/// The notification center takes it at its next check (within a minute).
/// Settings reads and writes the shared file, so it gets the same Focus (V1 Set also clears
/// the end time and the automatic source).
pub(crate) fn save_focus(mode: &str) {
    timed_focus(mode, 0, false)
}
pub(crate) fn timed_focus(mode: &str, end: i64, extend: bool) {
    // The Focus tile's icon turns on the one used last, wherever that was. (Off is not kept.)
    control_center::focus::used(mode);
    let (dnd, focus) = if mode == "dnd" {
        ("1", "")
    } else {
        ("0", mode)
    };
    Options::save("dnd", dnd);
    Options::save("focus", focus);
    if let Ok(mut shared) = glass_core::shared() {
        let until = if end > 0 {
            end.to_string()
        } else {
            String::new()
        };
        let since = if end == 0 {
            String::new()
        } else if extend {
            shared.get("focus_since").unwrap_or_default().to_owned()
        } else {
            control_center::focus::now_ticks().to_string()
        };
        let _ = shared.set_many([
            ("dnd", dnd),
            ("focus", focus),
            ("focus_until", &until),
            ("focus_since", &since),
            ("focus_auto", ""),
        ]);
    }
}
/// What a focus session does to quiet: the end it owns from now on (0: none), and what to
/// save. `ours`: Do Not Disturb still ends when the session said; `on`: quiet is on.
/// shortcut: quiet that was on already is left alone, so it is not extended if it ends during
/// the session; keep and restore the old mode if the owner asks.
fn session_step(
    q: crate::activities::Quiet,
    ours: bool,
    on: bool,
    now: i64,
) -> (i64, Option<(&'static str, i64, bool)>) {
    use crate::activities::Quiet::*;
    let end = |ms: u64| now + ms as i64 * 10_000;
    match q {
        // The owner changed quiet himself since: his choice stays.
        Move { .. } | End { .. } if !ours => (0, None),
        Begin { .. } if !ours && on => (0, None),
        Begin { left_ms, .. } | Move { left_ms, .. } => {
            (end(left_ms), Some(("dnd", end(left_ms), ours)))
        }
        End { .. } => (0, Some(("", 0, false))),
    }
}
/// The focus session's quiet, on disk; returns the end it owns. Whatever goes wrong, quiet
/// ends by itself at that time.
pub(crate) fn session_quiet(q: crate::activities::Quiet) -> i64 {
    use crate::activities::Quiet::*;
    let (Begin { was, .. } | Move { was, .. } | End { was }) = q;
    let ours = was != 0
        && glass_core::shared().is_ok_and(|s| {
            s.get("dnd") == Some("1") && s.get("focus_until") == Some(was.to_string().as_str())
        });
    let now = control_center::focus::now_ticks();
    let (end, save) = session_step(q, ours, quiet_now(), now);
    if let Some((mode, until, extend)) = save {
        timed_focus(mode, until, extend);
    }
    end
}
#[test]
fn a_focus_session_never_undoes_the_owners_own_quiet() {
    use crate::activities::Quiet::*;
    let left_ms = 1000;
    let on = |ours| Some(("dnd", 10_000_500, ours));
    for (was, ours, quiet, want) in [
        (0, false, false, (10_000_500, on(false))),
        // On already: left alone, nothing to put back.
        (0, false, true, (0, None)),
        // A second session extends the first one's quiet.
        (7, true, true, (10_000_500, on(true))),
    ] {
        assert_eq!(session_step(Begin { left_ms, was }, ours, quiet, 500), want);
    }
    let moved = |ours| session_step(Move { left_ms, was: 7 }, ours, ours, 500);
    assert_eq!(moved(true), (10_000_500, on(true)));
    assert_eq!(moved(false), (0, None), "Resume does not turn it back on");
    // At the ring its end is already past, so quiet reads as off.
    assert_eq!(
        session_step(End { was: 7 }, true, false, 500),
        (0, Some(("", 0, false)))
    );
    assert_eq!(session_step(End { was: 7 }, false, true, 500), (0, None));
}
/// Do Not Disturb or a Focus is on now, by hand or by its schedule. Reads the files.
pub(crate) fn quiet_now() -> bool {
    quiet(&Options::load(true))
}
fn quiet(o: &Options) -> bool {
    !o.active_mode(false).is_empty()
}
#[test]
fn quiet_now_reads_do_not_disturb_from_the_files() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-quiet-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let shared = dir.join("shared.txt");
    let own = dir.join("glass-v2-settings.txt");
    let now = || quiet(&Options::load_from(&shared, Some(&dir)));
    let set = |file: &Path, text: &str, age: u64| -> std::io::Result<()> {
        std::fs::write(file, text)?;
        let f = std::fs::File::options().write(true).open(file)?;
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(age))
    };
    assert!(!now(), "no file");
    set(&shared, "dnd=0\n", 60)?;
    set(&own, "dnd=1\n", 30)?;
    assert!(now(), "Control Center's own file");
    // Settings turned it off later, then on again.
    set(&shared, "dnd=0\n", 10)?;
    assert!(!now());
    set(&shared, "dnd=1\n", 5)?;
    assert!(now());
    std::fs::remove_dir_all(&dir)
}
/// The Focus mode on now ("dnd", "work", "gaming", "sleep" or ""), from the newer file.
pub(crate) fn load_focus(s: &mut control_center::state::State) {
    let o = Options::load(true);
    s.focus_mode = o.chosen(false).into();
    s.focus_until = if s.focus_mode.is_empty() {
        0
    } else {
        o.get("focus_until").parse().unwrap_or(0)
    };
    for (i, (mode, _)) in control_center::ui::FOCUS_MODES.iter().enumerate() {
        if let Some(list) = o.values.get(&format!("focus_{mode}")) {
            s.focus_apps.lists[i].clone_from(list);
        }
    }
    s.focus_apps.include_saved();
}
fn incoming(card: &Card) -> bool {
    let text = [
        card.title.trim().to_lowercase(),
        card.body.trim().to_lowercase(),
    ];
    !text.iter().any(|s| s.contains("missed"))
        && text.iter().any(|s| {
            [
                "incoming call",
                "incoming voice call",
                "incoming video call",
            ]
            .iter()
            .any(|p| {
                s.strip_prefix(p)
                    .is_some_and(|r| r.chars().next().is_none_or(|ch| !ch.is_alphanumeric()))
            }) || ["is calling", "is calling you"].iter().any(|p| {
                s.strip_suffix(p)
                    .is_some_and(|r| r.is_empty() || r.ends_with(' '))
            })
        })
}
impl Options {
    /// "Remind me" (V1 `notification_reminders`): card id and due time; negative once shown.
    fn later(&self) -> Vec<(Id, i64)> {
        self.get(LATER)
            .split(';')
            .filter_map(|row| {
                let (key, due) = row.split_once('=')?;
                let (id, created) = key.split_once(':')?;
                let due: i64 = due.parse().ok().filter(|d| *d != 0)?;
                Some((Id(id.parse().ok()?, created.parse().ok()?), due))
            })
            .take(16)
            .collect()
    }
    fn set_later(&mut self, rows: &[(Id, i64)], live: bool) {
        let value = rows
            .iter()
            .map(|(id, due)| format!("{}:{}={due}", id.0, id.1))
            .collect::<Vec<_>>()
            .join(";");
        if live {
            let _ = glass_core::shared().and_then(|mut store| store.set(LATER, &value));
        }
        self.values.insert(LATER.into(), value);
        when_chip::rows(self.later());
    }
    /// Set, move or (None) remove a card's reminder. One a day past due is dropped; 16 at most,
    /// where a new one takes the place of the oldest already shown. False: there was no room.
    fn remind(&mut self, id: Id, due: Option<i64>, at: i64, live: bool) -> bool {
        let mut rows = self.later();
        rows.retain(|r| r.0 != id && r.1.saturating_abs() > at - 86_400 * feed::SECOND);
        let mut saved = true;
        if let Some(due) = due {
            if rows.len() >= 16
                && let Some((i, _)) = (rows.iter().enumerate())
                    .filter(|r| r.1.1 < 0)
                    .min_by_key(|r| r.1.1.saturating_abs())
            {
                rows.remove(i);
            }
            saved = rows.len() < 16;
            if saved {
                rows.push((id, due));
            }
        }
        self.set_later(&rows, live);
        saved
    }
    /// The cards whose time came, for a banner: from the list, else the ones kept, and once
    /// the list has come (`listed`) a plain note for a message that is gone. A row stays
    /// pending until its banner is really made (`shown`).
    fn take_due(
        &self,
        cards: &[Card],
        kept: &[Card],
        at: i64,
        listed: bool,
        can_show: bool,
    ) -> Vec<Card> {
        // Not while banners are hidden (a game, the Center open): the row stays pending.
        if !can_show {
            return Vec::new();
        }
        (self.later().iter())
            .filter(|r| r.1 > 0 && r.1 <= at)
            .filter_map(|r| {
                (cards.iter().chain(kept).find(|c| c.id == r.0).cloned())
                    .or_else(|| listed.then(|| lost_card(r.0)))
            })
            .collect()
    }
    /// The banner for this message is on its way up: its due row is done.
    fn shown(&mut self, id: Id, at: i64, live: bool) {
        let mut rows = self.later();
        let mut done = false;
        for row in rows
            .iter_mut()
            .filter(|r| r.0 == id && r.1 > 0 && r.1 <= at)
        {
            row.1 = -row.1;
            done = true;
        }
        if done {
            self.set_later(&rows, live);
        }
    }
    /// The game that "After my game" rows waited for is gone: they are due now.
    fn after_game(&mut self, at: i64, live: bool) {
        let mut rows = self.later();
        for row in rows.iter_mut().filter(|r| r.1 == AFTER_GAME) {
            row.1 = at;
        }
        self.set_later(&rows, live);
    }
    fn waits_for_a_game(&self) -> bool {
        self.later().iter().any(|r| r.1 == AFTER_GAME)
    }
    /// How long until the next one is due.
    fn next_due(&self, at: i64) -> Duration {
        self.later()
            .iter()
            .filter(|r| r.1 > at && r.1 != AFTER_GAME)
            .map(|r| Duration::from_millis(((r.1 - at) as u64).div_ceil(10_000)))
            .min()
            .unwrap_or(Duration::from_secs(60))
    }
    fn load(live: bool) -> Self {
        if !live {
            return Self::default();
        }
        Self::load_from(Self::path(), Self::preferences().as_deref())
    }
    /// The shared file and the folder of Control Center's own one.
    fn load_from(shared: &Path, own: Option<&Path>) -> Self {
        let mut s = Self::default();
        s.reload(shared);
        for (key, value) in Self::own_in(own) {
            match key.as_str() {
                "desktop_layout" | "files_source" => {
                    s.values.insert(key, value);
                }
                "dnd" => s.dnd = value == "1",
                "focus" => s.focus_mode = value,
                _ => {}
            }
        }
        s.own_at = Self::own_at_in(own);
        s
    }
    fn own_at() -> Option<std::time::SystemTime> {
        Self::own_at_in(Self::preferences().as_deref())
    }
    fn own_at_in(dir: Option<&Path>) -> Option<std::time::SystemTime> {
        dir.and_then(|dir| dir.join("glass-v2-settings.txt").metadata().ok())
            .and_then(|m| m.modified().ok())
    }
    fn own() -> Vec<(String, String)> {
        Self::own_in(Self::preferences().as_deref())
    }
    fn own_in(dir: Option<&Path>) -> Vec<(String, String)> {
        let Some(file) =
            dir.and_then(|dir| std::fs::read_to_string(dir.join("glass-v2-settings.txt")).ok())
        else {
            return vec![];
        };
        file.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.into(), v.into()))
            .collect()
    }
    /// Take Do Not Disturb and Focus as Control Center last set them.
    fn refocus(&mut self) {
        let own = Self::own();
        let get = |k: &str| own.iter().find(|p| p.0 == k).map(|p| p.1.as_str());
        self.dnd = get("dnd") == Some("1");
        self.focus_mode = get("focus").unwrap_or_default().into();
        self.own_at = Self::own_at();
    }
    /// The shared V2 settings file (`glass_core::shared`, which imports V1's once on first open).
    fn path() -> &'static Path {
        static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        PATH.get_or_init(|| {
            let _ = glass_core::shared();
            glass_core::settings_dir()
                .unwrap_or_default()
                .join("glass-v2-settings.txt")
        })
    }
    fn widget_style(&self) -> Vec<(String, String)> {
        self.values
            .iter()
            .filter(|(k, _)| {
                k.starts_with("glass_")
                    || matches!(
                        k.as_str(),
                        "dim_widgets" | "oled_protection" | "clock_rests_on_battery"
                    )
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
    fn reload(&mut self, path: &Path) -> bool {
        let Ok(meta) = path.metadata() else {
            return false;
        };
        let Ok(stamp) = meta.modified() else {
            return false;
        };
        if self.modified == Some((stamp, meta.len())) {
            return false;
        }
        let Ok(raw) = std::fs::read_to_string(path) else {
            return false;
        };
        if raw.is_empty() {
            return false;
        }
        let mut s = Self {
            dnd: self.dnd,
            focus_mode: std::mem::take(&mut self.focus_mode),
            own_at: self.own_at,
            modified: Some((stamp, meta.len())),
            ..Default::default()
        };
        for line in raw.trim_start_matches('\u{feff}').lines() {
            if let Some((k, v)) = line.split_once('=') {
                if k == "games_manual" {
                    s.games = glass_core::decode(v, 3)
                        .into_iter()
                        .filter_map(|r| r.into_iter().next())
                        .collect()
                } else if kept(k) {
                    s.values.insert(k.into(), v.into());
                }
            }
        }
        *self = s;
        true
    }
    fn preferences() -> Option<std::path::PathBuf> {
        Some(
            std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("GlassV2")
                .join("Notifications"),
        )
    }
    fn save(key: &str, value: &str) {
        if let Some(dir) = Self::preferences()
            && let Ok(mut settings) = glass_core::Settings::open(&dir, None)
        {
            let _ = settings.set(key, value);
        }
    }
    fn get(&self, k: &str) -> &str {
        self.values.get(k).map_or("", String::as_str)
    }
    // V1 stores UTC .NET ticks. The Windows feed uses FILETIME ticks.
    const EPOCH: i64 = 504_911_232_000_000_000;
    fn paused(&self, app: &str, at: i64) -> Option<i64> {
        let key = feed::pause_key(app)?;
        let end = self
            .get(&key)
            .parse::<i64>()
            .ok()?
            .checked_sub(Self::EPOCH)?;
        (end > at && end <= 2_650_467_743_999_999_999).then_some(end)
    }
    fn pause(&mut self, app: &str, minutes: Option<u32>, at: i64, live: bool) -> bool {
        let Some(key) = feed::pause_key(app) else {
            return false;
        };
        let value = match minutes {
            None => "0".into(),
            Some(m) => {
                let Some(end) = feed::pause_end(at, m) else {
                    return false;
                };
                (end + Self::EPOCH).to_string()
            }
        };
        if live
            && glass_core::shared()
                .and_then(|mut store| store.set(&key, &value))
                .is_err()
        {
            return false;
        }
        self.values.insert(key, value);
        true
    }
    /// The card as it may be shown: plain text, and nothing of it with previews off.
    fn protect(&self, card: &mut Card) {
        let (title, body) = (plain(&card.title), plain(&card.body));
        if *title != card.title || *body != card.body {
            let (title, body) = (title.into_owned(), body.into_owned());
            let n = std::sync::Arc::make_mut(card);
            (n.title, n.body) = (title, body);
        }
        if self.get("notify_preview") == "never" {
            let n = std::sync::Arc::make_mut(card);
            n.title = String::from("Notification");
            n.buttons.clear();
            n.body.clear()
        }
    }
    /// Focus as the newer file left it: Control Center's / the NC's own, or the shared one
    /// (Settings; V1's state imported once).
    fn chosen(&self, game: bool) -> &str {
        let shared = if self.get("dnd") == "1" {
            "dnd"
        } else {
            self.get("focus")
        };
        let own = if self.dnd { "dnd" } else { &self.focus_mode };
        if self.own_at > self.modified.map(|m| m.0) && own != shared {
            return own;
        }
        let mode = shared;
        let expiry = self.get("focus_until").parse::<i64>().unwrap_or(0);
        let ended = expiry > 0 && expiry <= control_center::focus::now_ticks();
        // V1 Focus auto: Gaming that a game turned on lasts only while a game runs.
        let auto = mode == "gaming" && self.get("focus_auto") == "game" && !game;
        if ended || auto { "" } else { mode }
    }
    #[cfg(test)]
    fn focus(&self, game: bool) -> bool {
        !self.active_mode(game).is_empty()
    }
    fn active_mode(&self, game: bool) -> &str {
        let chosen = self.chosen(game);
        if !chosen.is_empty() {
            return chosen;
        }
        if game && self.get("focus_sched_gaming") != "0" {
            return "gaming";
        }
        let t = preview::time();
        ["work", "sleep", "dnd"]
            .into_iter()
            .find(|m| {
                schedule(
                    self.get(&format!("focus_sched_{m}")),
                    (t.wDayOfWeek as usize + 6) % 7,
                    t.wHour * 60 + t.wMinute,
                )
            })
            .unwrap_or("")
    }
    fn allowed(&self, mode: &str, card: &Card) -> bool {
        if mode.is_empty() || card.id.0 == u32::MAX {
            return true;
        }
        if card.app.is_empty() {
            return mode != "dnd";
        }
        let list = self
            .values
            .get(&format!("focus_{mode}"))
            .map_or_else(|| control_center::focus::defaults(mode), String::as_str);
        incoming(card)
            || control_center::focus::listed(list, &card.name)
            || control_center::focus::listed(list, &card.app)
    }
    fn motion(&self, key: &str) -> Motion {
        Motion::resolve(
            Preset::Default,
            key,
            |k| self.values.get(k).map(String::as_str),
            glass_ui::windows_motion().unwrap_or(false),
            false,
            false,
        )
    }
    /// Re-read Windows animations, power and the game gate (on each open).
    pub(super) fn fresh(&self, key: &str) -> Motion {
        Motion::current(Preset::Default, key, |k| {
            self.values.get(k).map(String::as_str)
        })
    }
    fn duration(&self) -> Duration {
        Duration::from_secs(
            self.get("banner_secs")
                .parse::<u64>()
                .unwrap_or(6)
                .clamp(1, 60),
        )
    }
}
struct Surface<'a> {
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
}
impl<'a> Surface<'a> {
    fn parts(&mut self) -> (&mut Input, &mut Host<'a>, &[usize]) {
        (&mut self.input, &mut self.host, &self.keys)
    }
}
fn type_unit(text: &mut String, high: &mut Option<u16>, c: u16) {
    type_unit_with(text, high, c, glass_sys::lyrics_paste::read)
}
fn type_unit_with(
    text: &mut String,
    high: &mut Option<u16>,
    c: u16,
    paste: impl FnOnce() -> Option<String>,
) {
    let prior = high.take();
    // Ctrl+V (22): the clipboard on one line, inside the same cap.
    if c == 22 {
        let clip = paste().unwrap_or_default().replace("\r\n", " ");
        for ch in clip.chars() {
            let ch = if matches!(ch, '\n' | '\r' | '\t') {
                ' '
            } else {
                ch
            };
            if ch.is_control() {
                continue;
            }
            if text.len() + ch.len_utf8() > 1024 {
                break;
            }
            text.push(ch);
        }
        return;
    }
    // Ctrl+Backspace (127): the last word.
    if c == 127 {
        text.truncate(text.trim_end().len());
        let word = text.rfind(char::is_whitespace).map_or(0, |i| {
            i + text[i..].chars().next().map_or(1, char::len_utf8)
        });
        text.truncate(word);
        return;
    }
    if c == 8 {
        text.pop();
        return;
    }
    if (0xd800..=0xdbff).contains(&c) {
        *high = Some(c);
        return;
    }
    let ch = if (0xdc00..=0xdfff).contains(&c) {
        prior.and_then(|v| char::decode_utf16([v, c]).next()?.ok())
    } else {
        char::from_u32(c.into())
    };
    if let Some(ch) = ch
        && !ch.is_control()
        && text.len() + ch.len_utf8() <= 1024
    {
        text.push(ch)
    }
}
#[test]
fn draft_unicode() {
    let mut s = String::new();
    let mut h = None;
    for c in "A🎵".encode_utf16() {
        type_unit(&mut s, &mut h, c)
    }
    assert_eq!(s, "A🎵");
    type_unit(&mut s, &mut h, 8);
    assert_eq!(s, "A");
    assert_eq!(ago(feed::today() - 1), "Yesterday");
}
/// A Windows toast no longer listed. Reminders (no app) are Glass's own, never listed.
fn withdrawn(card: &Card, listed: &[Card]) -> bool {
    !card.app.is_empty() && !listed.iter().any(|c| c.id == card.id)
}
#[test]
fn ended_call_closes_its_banner() {
    let cards = feed::fixtures(2, feed::now());
    assert!(!withdrawn(&cards[0], &cards));
    assert!(withdrawn(&cards[0], &cards[1..]));
    let reminder = Card::new(feed::Note {
        app: String::new(),
        ..(*cards[0]).clone()
    });
    assert!(!withdrawn(&reminder, &[]));
}
/// Windows took the banner's toast back; an open reply box stays, its draft is the user's.
fn taken_back(replying: bool, card: &Card, listed: &[Card]) -> bool {
    !replying && withdrawn(card, listed)
}
/// A Focus mode that just began drops the banner, never one being replied to.
fn focus_drops(replying: bool, allowed: bool) -> bool {
    !replying && !allowed
}
#[test]
fn an_open_reply_keeps_its_banner() {
    let cards = feed::fixtures(2, feed::now());
    assert!(taken_back(false, &cards[0], &cards[1..]));
    assert!(!taken_back(true, &cards[0], &cards[1..]));
    assert!(focus_drops(false, false) && !focus_drops(false, true));
    assert!(!focus_drops(true, false));
}
// Rotate the displayed bindings together, leaving the shared inbox order intact.
fn advance_actions(card: &mut Card) -> bool {
    if card.buttons.len() <= 2 {
        return false;
    }
    std::sync::Arc::make_mut(card).buttons.rotate_left(2);
    true
}

#[test]
fn overflow_keeps_reply_binding_and_inbox_order() {
    let mut card = timer_card(0);
    assert!(!advance_actions(&mut card));
    for i in 0..3 {
        let mut button = feed::actions::Button::default();
        button.label = i.to_string();
        button.input = (i == 2).then(|| "reply".into());
        std::sync::Arc::make_mut(&mut card).buttons.push(button);
    }
    let inbox = card.clone();
    for expected in ["2", "1", "0"] {
        assert!(advance_actions(&mut card));
        assert_eq!(card.buttons[0].label, expected);
        assert_eq!(card.buttons[0].input.is_some(), expected == "2");
        assert_eq!(inbox.buttons[0].label, "0");
    }
}

struct Banner<'a> {
    /// Where it dropped in; its reply editor opens there.
    at: [i32; 2],
    tone: Tone,
    // MenuFocus must restore the prior foreground before DestroyWindow.
    reply: Option<(glass_ui::MenuFocus, usize, String)>,
    high: Option<u16>,
    retry_requested: bool,
    sending: Option<(Option<Instant>, std::sync::mpsc::Receiver<bool>)>,
    surface: Surface<'a>,
    card: Card,
    until: Instant,
    held: bool,
    updates: u32,
    deferred: Option<Card>,
    /// Buttons at once and a minute on screen.
    urgent: bool,
    /// The card under the finger: no timeout and no re-layout until it is let go.
    swipe: Option<list::Pull>,
    /// Waiting banners whose edges stand behind it.
    edges: usize,
    /// As tall as the card it came forward behind, while that one leaves. The same plate takes
    /// over the glass's picture; a read now would show the old card.
    height: Option<u32>,
}
const LATER: &str = "notification_reminders";
/// The due time of an "After my game" row, until that game's window is gone.
const AFTER_GAME: i64 = i64::MAX;
/// A game that stays gone this long is over (a game may remake its window).
const GAME_OVER: Duration = Duration::from_secs(20);
/// The game the "After my game" rows wait for: its window and process, in memory only.
#[derive(Default)]
struct AfterGame {
    window: Option<(isize, u32)>,
    gone: Option<Instant>,
}
impl AfterGame {
    /// `waiting`: a row waits. `front`: the game in front now. `alive`: the watched window is
    /// still there, the same program's. True once: the game is over.
    fn step(
        &mut self,
        waiting: bool,
        front: Option<(isize, u32)>,
        alive: impl FnOnce((isize, u32)) -> bool,
        now: Instant,
    ) -> bool {
        if !waiting {
            *self = Self::default();
        } else if front.is_some() {
            (self.window, self.gone) = (front, None);
        } else if let Some(window) = self.window {
            if alive(window) {
                self.gone = None;
            } else if now.saturating_duration_since(*self.gone.get_or_insert(now)) >= GAME_OVER {
                *self = Self::default();
                return true;
            }
        }
        false
    }
    /// A wake is needed only while the window is gone and the wait runs.
    fn wait(&self, now: Instant) -> Option<Duration> {
        Some((self.gone? + GAME_OVER).saturating_duration_since(now))
    }
}
/// Only a game counts: full-screen video and slides hold banners too.
fn is_game(listed: bool, blocked: bool, kind: impl FnOnce() -> desktop::FullscreenKind) -> bool {
    listed || blocked && kind() == desktop::FullscreenKind::Game
}
/// The window in front and its process.
fn front_window() -> Option<(isize, u32)> {
    let front = desktop::front_window();
    (desktop::windows().ok()?.iter())
        .find(|w| w.hwnd.0 as isize == front)
        .map(|w| (front, w.pid))
}
/// The window is still that program's. (A failed look says yes: it is asked again.)
fn still_there((window, pid): (isize, u32)) -> bool {
    desktop::windows().map_or(true, |all| {
        all.iter()
            .any(|w| w.hwnd.0 as isize == window && w.pid == pid)
    })
}
/// A due reminder whose message Windows no longer lists: said, never silent.
fn lost_card(id: Id) -> Card {
    std::sync::Arc::new(feed::Note {
        id,
        app: String::new(),
        icon: None,
        buttons: vec![],
        name: "Reminder".into(),
        title: "Reminder".into(),
        body: "The message is no longer in the list".into(),
    })
}
/// How long until the ShareX look is due again: none while a game or full screen holds the
/// desktop, and not before 5 s with the screen off.
fn capture_wait(capture: &Capture, blocked: bool, screen_off: bool) -> Duration {
    if blocked {
        Duration::from_secs(60)
    } else if screen_off {
        capture.wait().max(Duration::from_secs(5))
    } else {
        capture.wait()
    }
}
/// Fog on the panel: the switch, the weather, and nothing that asks for plain glass or rest.
fn foggy(switch: &str, weather: bool, solid: bool, saver: bool, game: bool) -> bool {
    !matches!(switch, "0" | "off" | "false") && weather && !solid && !saver && !game
}
/// The shared settings these panels keep.
fn kept(k: &str) -> bool {
    k.starts_with("notify_pause_")
        || k.starts_with("live_")
        || k == "focus"
        || k.starts_with("glass_")
        || k.starts_with("focus_")
        || k.starts_with("widget_")
        || k == "lyrics"
        || k == LATER
        || k == "message_time_chip"
        || k == "memory"
        || k.starts_with("lyrics_")
        || k.starts_with("wsize_")
        || k.starts_with("pos_")
        || k.starts_with("anim")
        || k == "clock_rests_on_battery"
        || matches!(
            k,
            "banner_secs"
                | "dnd"
                | "login_code_chip"
                | "notify_preview"
                | "dim_widgets"
                | "oled_protection"
                | "reduce_motion"
                | "appearance"
        )
}
#[test]
fn light_or_dark_reaches_the_panels() {
    assert!(kept("appearance") && kept("reduce_motion") && !kept("unrelated"));
    assert!(kept("clock_rests_on_battery"));
}
/// V1 Countdown.Done's note. Its own id range, so it never matches a Windows notification.
fn timer_card(at: i64) -> Card {
    std::sync::Arc::new(feed::Note {
        id: Id(u32::MAX, at),
        app: String::new(),
        icon: None,
        buttons: vec![],
        name: "Timer".into(),
        title: "Timer done".into(),
        body: "Your timer has ended".into(),
    })
}
/// A focus session ended.
fn break_card(at: i64) -> Card {
    let mut card = timer_card(at);
    let n = std::sync::Arc::make_mut(&mut card);
    (n.name, n.title) = ("Focus".into(), "Take a break".into());
    n.body = "Your focus time is over".into();
    card
}
/// The made-up note Settings asks for; its own id, like the timer's.
fn sample_card(at: i64) -> Card {
    std::sync::Arc::new(feed::Note {
        id: Id(u32::MAX - 1, at),
        app: String::new(),
        icon: None,
        buttons: vec![],
        name: "Glass".into(),
        title: "Sample banner".into(),
        body: "This is how a notification looks".into(),
    })
}
#[test]
fn timer_banner_is_its_own_note() {
    let c = timer_card(42);
    assert_eq!((c.name.as_str(), c.title.as_str()), ("Timer", "Timer done"));
    assert!(c.id == Id(u32::MAX, 42));
    let b = break_card(42);
    assert!(b.id == c.id && b.title == "Take a break");
}
/// A call, alarm or reminder (its toast's own scenario, or a call by its text).
fn ringing(card: &Card) -> bool {
    feed::urgent(card.id) || incoming(card)
}
/// How long this card's banner stays.
fn lasts(o: &Options, card: &Card) -> Duration {
    if ringing(card) {
        Duration::from_secs(60)
    } else {
        o.duration()
    }
}
/// `merges`, and never over a call (78): only its own update may replace it.
fn replaces(current: &Card, replying: bool, urgent: bool, new: &Card, ringing_now: bool) -> bool {
    merges(current, replying, new) && (current.id == new.id || !ringing_now && !urgent)
}
/// The card a fresh notification replaces on the banner that is up.
fn merges(current: &Card, replying: bool, new: &Card) -> bool {
    current.app == new.app
        && (current.id == new.id
            || !replying && !new.app.is_empty() && !ringing(current) && !ringing(new))
}
/// A card that waits for its banner, and how many messages of its app it took over.
type Waiting = (Card, u32);
/// The newest of `updates` + 1 messages of one app: its sender line says so.
fn counted(mut card: Card, updates: u32) -> Card {
    if updates > 0 {
        let note = std::sync::Arc::make_mut(&mut card);
        note.name = format!("{} · {} updates", note.name, updates.saturating_add(1));
    }
    card
}
/// What Windows reports newest first, in the order it was sent: a burst ends on its last message.
fn in_order(mut fresh: Vec<Card>) -> Vec<Card> {
    fresh.sort_by_key(|c| (c.id.1, c.id.0));
    fresh
}
/// The same toast again, or (78) a burst from one app: one banner, counted, on screen or still
/// waiting. True when the card waits for a banner of its own.
fn deliver(
    ui: &Ui,
    o: &Options,
    banner: &mut Option<Banner>,
    queue: &mut VecDeque<Waiting>,
    card: Card,
    calls: &HashSet<Id>,
) -> Result<bool> {
    let busy = |b: &Banner| b.reply.is_some() || b.sending.is_some();
    let ringing_now = calls.contains(&card.id);
    if let Some(current) = banner
        .as_mut()
        .filter(|b| replaces(&b.card, busy(b), b.urgent, &card, ringing_now))
    {
        if !busy(current) {
            current.urgent = ringing(&card) || ringing_now;
            current.updates = current.updates.saturating_add(1);
            let card = counted(card, current.updates);
            if current.held || current.swipe.is_some() {
                current.deferred = Some(card);
                return Ok(false);
            }
            wear(current.tone);
            current.card = card;
            current.rebuild(ui, false, o)?;
            current.until = Instant::now() + current.stay(o);
        }
    } else if let Some((slot, updates)) = queue
        .iter_mut()
        .find(|(n, _)| replaces(n, false, calls.contains(&n.id), &card, ringing_now))
    {
        *updates = updates.saturating_add(1);
        *slot = counted(card, *updates);
    } else if queue.len() < 32 {
        queue.push_back((card, 0));
        return Ok(true);
    }
    Ok(false)
}
fn banner_tree(ui: &Ui, card: &Card, hover: bool) -> Result<Node> {
    banner_sized(ui, card, hover, None)
}
/// `height`: that of the card it comes forward behind, until that one is gone.
fn banner_sized(ui: &Ui, card: &Card, hover: bool, height: Option<u32>) -> Result<Node> {
    let body = message_least(ui, card, WIDTH, 10, hover, false, height.unwrap_or(0))?;
    let h = height.unwrap_or(body.size().1.min(banner_limit()));
    let body = if body.size().1 > h {
        body.viewport(h)?.keyed(2)
    } else {
        body
    };
    Ok(glass(WIDTH, h, 1)?.with_children(vec![(0, 0, body)])?)
}
/// Margin around the banner window (no root clip) so the bouncy drop's overshoot
/// (~2 DIP) is drawn instead of cut, without a clear strip in the tree (H-B1-1).
const DROP_ROOM: u16 = 4;
/// From the card to the screen's edge (`origin`): the window reaches it, so a card flicked
/// away slides off the screen instead of being cut.
/// shortcut: a press on this strip beside a banner does not reach the app behind; give the
/// engine a cross-process gap if that is ever noticed.
const EDGE: u32 = 16;
/// Owner pick: banners drop 56 DIP on the bouncy spring and lift out in 250 ms.
const DROP: f32 = -56.;
const LIFT: glass_ui::Appear = glass_ui::Appear {
    ms: 250.,
    offset: [0., -24.],
    ..glass_ui::Appear::EXIT
};
/// The card edges of waiting banners (their group's key) and how much of each shows.
const STACK: usize = 31;
const PEEK: u32 = 8;
/// The waiting edges go with the card in front of them, once the next one stands there.
const EDGES_OUT: glass_ui::Appear = glass_ui::Appear {
    delay: 200.,
    scale: 1.,
    ..glass_ui::Appear::EXIT
};
/// With a card behind it, the leaving card's words go first and its glass lifts on alone: the
/// next one's words come (`FORWARD`) only when these are gone.
const WORDS_OUT: glass_ui::Appear = glass_ui::Appear {
    ms: 100.,
    scale: 1.,
    ..glass_ui::Appear::EXIT
};
/// Owner's pick (D8): the next banner comes forward from behind the one that lifted away.
const FORWARD: glass_ui::Appear = glass_ui::Appear {
    ms: 250.,
    delay: WORDS_OUT.ms,
    offset: [0., 12.],
    scale: 0.96,
    curve: glass_ui::Curve::Out,
};
/// How many card edges stand behind the banner: the ones that would show next, 2 at most.
fn waiting(queue: &VecDeque<Waiting>, o: &Options, at: i64) -> usize {
    queue
        .iter()
        .filter(|(c, _)| o.paused(&c.app, at).is_none())
        .take(2)
        .count()
}
/// The live banner window's tree: the glass (key 1) in a transparent root, so the
/// glass moves on its own layer (drop in, lift out) and `edges` waiting cards stay behind it.
fn banner_window(ui: &Ui, card: &Card, hover: bool, edges: usize) -> Result<Node> {
    stacked_window(banner_tree(ui, card, hover)?, edges)
}
fn stacked_window(tree: Node, edges: usize) -> Result<Node> {
    let h = tree.size().1;
    let behind = PEEK * edges as u32;
    let mut parts = vec![];
    if edges > 0 {
        let mut stack = vec![];
        for i in 0..edges as u32 {
            let inset = 8 * (i + 1);
            let edge = list::stack_edge(WIDTH - 2 * inset, 22, PEEK, list::Edge::bare(i))?;
            stack.push((inset, i * PEEK, edge.keyed(STACK + 1 + i as usize)));
        }
        let up = list::tucked(22);
        let group = Node::leaf(WIDTH, up + behind, Paint::Empty)?.keyed(STACK);
        parts.push((0, h - up, group.with_children(stack)?));
    }
    parts.push((0, 0, tree));
    Ok(Node::leaf(WIDTH + EDGE, h + behind, Paint::Empty)?
        .keyed(30)
        .transparent()
        .with_children(parts)?)
}
/// Swap the reply's Send/Sending/Pending/Retry chip with a crossfade.
fn reply_status(
    ui: &Ui,
    host: &mut Host,
    card: &Card,
    draft: &str,
    word: &str,
    o: &Options,
) -> Result<()> {
    let m = o.motion("banner");
    host.animate_tree(reply_view(ui, card, draft, word)?, m)?;
    let label = (1usize << 54) + 15;
    if host.layer(label).is_ok() {
        host.reveal(label, false, m)?;
    }
    Ok(())
}
fn reply_tree(ui: &Ui, n: &Card, draft: &str) -> Result<Node> {
    reply_view(ui, n, draft, "Send")
}
fn reply_view(ui: &Ui, n: &Card, draft: &str, action: &str) -> Result<Node> {
    let title = text(
        ui,
        if n.title.is_empty() {
            &n.name
        } else {
            &n.title
        },
        14.,
        270,
        WHITE,
    )?
    .keyed(16);
    let context = text(ui, n.body.lines().next().unwrap_or(""), 13., 320, MUTED)?.keyed(20);
    let line = if draft.is_empty() {
        "Write a reply…".into()
    } else {
        let start = draft.char_indices().rev().nth(30).map_or(0, |v| v.0);
        format!("{}│", &draft[start..])
    };
    Ok(glass(WIDTH, 128, 1)?.with_children(vec![
        (18, 14, title),
        (18, 39, context),
        (314, 8, chip(ui, "×", 28, 11, false)?),
        (
            14,
            74,
            rect(248, 38, thin(0x27ffffff), 16.)?
                .keyed(18)
                .with_children(vec![(11, 9, text(ui, &line, 13., 224, MUTED)?.keyed(19))])?,
        ),
        (270, 79, chip(ui, action, 70, 15, !draft.trim().is_empty())?),
    ])?)
}
fn banner_limit() -> u32 {
    (preview::screen_height() * 100 / preview::display().percent)
        .saturating_sub(220)
        .clamp(184, 720)
}
/// The bar's open panel as (left, right) in screen pixels; a new banner keeps off it.
static PANEL: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
type Wake = Box<dyn Fn() + Send + Sync>;
/// Wakes the banner loop: a panel that opens moves the banner on screen out of its way. Every
/// run of the loop puts its own here: one that starts again is a new thread.
static MOVE: std::sync::Mutex<Option<Wake>> = std::sync::Mutex::new(None);
fn wake_with(wake: Wake) {
    if let Ok(mut slot) = MOVE.lock() {
        *slot = Some(wake);
    }
}
pub(crate) fn panel_at(span: Option<(i32, i32)>) {
    let changed = PANEL
        .lock()
        .is_ok_and(|mut panel| std::mem::replace(&mut *panel, span) != span);
    if changed
        && let Ok(slot) = MOVE.lock()
        && let Some(wake) = &*slot
    {
        wake()
    }
}
/// The loop that runs now hears of a panel, not the one before it.
#[test]
fn a_restarted_center_hears_of_panels() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };
    let heard = [0, 1].map(|_| Arc::new(AtomicUsize::new(0)));
    for (i, count) in heard.iter().enumerate() {
        let count = count.clone();
        wake_with(Box::new(move || {
            count.fetch_add(1, SeqCst);
        }));
        panel_at(Some((-9000 - i as i32, -8000)));
    }
    assert_eq!(heard.map(|h| h.load(SeqCst)), [1, 1]);
    panel_at(None);
    if let Ok(mut slot) = MOVE.lock() {
        *slot = None;
    }
    // Set at every run, and kept in nothing that takes only the first.
    let source = include_str!("mod.rs");
    assert!(source.contains(concat!("    wake_with(Box::new(", "preview::wake()));")));
    assert!(!source.contains(concat!("MOVE: std::sync::", "OnceLock")));
}
/// The same for ModePicker's panel, a program of its own.
static COMPANION: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
/// ModePicker's panel with its gap to the screen's right edge (DIP).
const COMPANION_ROOM: u32 = 420 + 12;
/// ModePicker's panel holds the front whenever it is open (it closes once that is lost), so
/// this looks only when the front changes; its foreground event wakes the loop.
/// (Only ModePicker: Grab's overlay is one of our programs too and takes the front.)
/// shortcut: its other pop-ups (quick note, snippets) move a banner aside too, read the
/// window's own rectangle in glass-sys if that is ever unwanted.
fn watch_companion(front: &mut isize) {
    let now = desktop::front_window();
    if std::mem::replace(front, now) == now {
        return;
    }
    let open = companion_front(
        glass_sys::mission::glass_in_front(),
        glass_sys::mission::front_exe().as_deref(),
        glass_sys::mission::front_app() == Some(now),
    );
    companion_at(open.then(preview::display).map(|d| (d.pixels, d.percent)));
}
/// `glass`: it comes from our own folder.
fn companion_front(glass: bool, exe: Option<&str>, app_window: bool) -> bool {
    let panel = exe.is_some_and(|e| e.eq_ignore_ascii_case("ModePickerV2.exe"));
    glass && panel && !app_window
}
fn companion_at(screen: Option<(i32, u32)>) {
    if let Ok(mut span) = COMPANION.lock() {
        *span =
            screen.map(|(right, percent)| (right - (COMPANION_ROOM * percent / 100) as i32, right));
    }
}
/// ModePicker's windows at a banner's height, its panel closed or open: its question card comes
/// by itself, in the banner's own corner, and never takes the front.
static CARDS: std::sync::Mutex<Vec<(i32, i32)>> = std::sync::Mutex::new(Vec::new());
/// The empty edge around ModePicker's cards (DIP), part of their windows.
const COMPANION_EDGE: u32 = 12;
/// A window came or went since they were read. Only a banner and the bar's tips ask where they
/// are, so they are read again when one does, not at every window event.
static CARDS_OLD: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
fn cards_at(windows: &[[i32; 4]]) {
    let px = |v: u32| (v * preview::display().percent / 100) as i32;
    let (edge, top) = (px(COMPANION_EDGE), origin(WIDTH)[1]);
    if let Ok(mut cards) = CARDS.lock() {
        cards.clear();
        cards.extend(
            (windows.iter())
                .filter(|r| r[1] + edge < top + px(184) && r[3] - edge > top)
                .map(|r| (r[0] + edge, r[2] - edge)),
        );
    }
}
/// ModePicker's cards as they stand now, read again if a window came or went.
fn cards() -> Vec<(i32, i32)> {
    // Held while they are read: the bar's thread asks too, and must not get the old places.
    if let Ok(mut old) = CARDS_OLD.lock()
        && std::mem::take(&mut *old)
    {
        cards_at(&desktop::glass_windows("ModePickerV2.exe"));
    }
    CARDS.lock().map(|c| c.clone()).unwrap_or_default()
}
/// One of ModePicker's cards stands somewhere between `left` and `right`; the bar's tips keep
/// off it.
pub(crate) fn card_in(left: i32, right: i32) -> bool {
    (cards().iter()).any(|(from, to)| *from < right && *to > left)
}
/// What a banner keeps off: the bar's open panel, ModePicker's, and its cards.
fn taken() -> Vec<(i32, i32)> {
    let read = |span: &std::sync::Mutex<Option<(i32, i32)>>| span.lock().ok().and_then(|p| *p);
    let companion = read(&COMPANION);
    let mut all: Vec<_> = [read(&PANEL), companion].into_iter().flatten().collect();
    all.extend(cards());
    all
}
/// The banner on screen as (left, right) in screen pixels; the bar's tips keep off it.
static ON_SCREEN: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
/// A banner hangs somewhere between `left` and `right`.
pub(crate) fn banner_in(left: i32, right: i32) -> bool {
    let banner = ON_SCREEN.lock().ok().and_then(|b| *b);
    banner.is_some_and(|(from, to)| from < right && to > left)
}
fn banner_at(x: Option<i32>) {
    let width = (WIDTH * preview::display().percent / 100) as i32;
    if let Ok(mut on) = ON_SCREEN.lock() {
        *on = x.map(|x| (x, x + width));
    }
}
#[test]
fn a_tip_waits_for_the_banner_under_it_only() {
    banner_at(Some(1000));
    assert!(banner_in(900, 1001) && !banner_in(700, 1000));
    banner_at(None);
    assert!(!banner_in(0, 5000));
}
/// Where a banner `width` wide goes: its corner `x`, or left of what is `taken` there.
fn clear_of(mut x: i32, width: i32, taken: &[(i32, i32)]) -> i32 {
    // (each step goes further left)
    while let Some(&(left, _)) = taken
        .iter()
        .find(|(left, right)| *left < x + width && *right > x && *left >= width)
    {
        x = left - width;
    }
    x
}
/// A panel or card lies on a banner that stands at `x`.
fn over_banner(x: i32) -> bool {
    let width = (WIDTH * preview::display().percent / 100) as i32;
    taken()
        .iter()
        .any(|(left, right)| *left < x + width && *right > x)
}
fn origin(w: u32) -> [i32; 2] {
    let d = preview::display();
    let width = ((w + 16) * d.percent / 100) as i32;
    [
        d.pixels - width,
        d.preview_y(38) + (44 * d.percent / 100) as i32,
    ]
}
/// A banner keeps off the open dropdown and ModePicker; the Notification Center and gallery stay.
fn banner_origin(w: u32) -> [i32; 2] {
    let d = preview::display();
    let width = ((w + 16) * d.percent / 100) as i32;
    let [x, y] = origin(w);
    [clear_of(x, width, &taken()), y]
}
/// (close the Notification Center, remember it was a press outside) for this turn.
fn leaves(showing: bool, lost: bool, outside: bool) -> (bool, bool) {
    // A press outside also takes the focus: remembered either way, or the release reopens.
    let away = outside && showing;
    (lost || away, away)
}
#[test]
fn a_press_that_also_takes_the_focus_is_remembered() {
    // The second click on the clock: the press both deactivates it and lands outside.
    assert_eq!(leaves(true, true, true), (true, true));
    assert_eq!(leaves(true, false, true), (true, true));
    assert_eq!(leaves(true, true, false), (true, false), "Alt+Tab");
    assert_eq!(leaves(false, false, true), (false, false));
}
#[test]
fn a_banner_steps_aside_for_a_panel_that_opens_over_it() -> Result<()> {
    panel_at(None);
    let (corner, banner) = (origin(WIDTH), banner_origin(WIDTH));
    let under = corner[0] + 1;
    panel_at(Some((under - 1, under + 400)));
    let (panel, note) = (origin(WIDTH), banner_origin(WIDTH));
    panel_at(None);
    assert_eq!(banner, corner);
    assert_eq!(
        panel, corner,
        "the Notification Center and gallery stay put"
    );
    assert!(note[0] < corner[0], "{note:?}");
    // (one test for all of it: the open panel is one per process)
    let ui = Ui::new_proof()?;
    let o = Options::default();
    panel_at(None);
    let mut b = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    assert!(!b.in_the_way());
    let x = b.at[0];
    panel_at(Some((x - 40, x + 300)));
    assert!(b.in_the_way(), "both are clear: neither could be read");
    b.held = true;
    assert!(!b.in_the_way(), "not from under the pointer");
    panel_at(Some((x - 900, x - 200)));
    b.held = false;
    assert!(!b.in_the_way(), "a panel beside it");
    panel_at(Some((x - 40, x + 300)));
    let beside = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    assert!(beside.at[0] < x && !beside.in_the_way(), "and stays there");
    panel_at(None);
    assert!(
        beside.in_the_way(),
        "back to its corner once the panel is gone"
    );
    // Moved aside for one panel, then another opens further left, on top of it.
    let at = beside.at[0];
    panel_at(Some((at - 160, at + 180)));
    let over = beside.in_the_way();
    panel_at(None);
    assert!(over && at + 180 < x, "the second panel lies on it");
    // ModePicker's panel, tall enough to reach the banner's corner: beside it, then back.
    let d = preview::display();
    companion_at(Some((d.pixels, d.percent)));
    let (first, moved) = (b.in_the_way(), banner_origin(WIDTH)[0]);
    let next = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    let clear = !next.in_the_way() && !over_banner(next.at[0]);
    companion_at(None);
    assert!(first && clear && next.at[0] == moved && moved < x);
    assert!(next.in_the_way() && !b.in_the_way());
    // Its question card in the same corner, the panel closed: where the live test saw it
    // (2078,60 794x312 on this screen), measured from the right edge.
    let px = |v: u32| (v * d.percent / 100) as i32;
    let y = b.at[1] - px(8);
    let card = [d.pixels - px(401), y, d.pixels - px(4), y + px(156)];
    cards_at(&[card]);
    // A tip of the bar waits over the card, and only over it.
    let edge = card[0] + px(12);
    assert!(card_in(edge - 1, edge + 1) && !card_in(edge - px(200), edge));
    let first = b.in_the_way();
    let next = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    let gap = card[0] + px(12) - (next.at[0] + px(WIDTH));
    assert!(first && !next.in_the_way() && gap == px(16), "{gap}");
    // The panel opens too and its card steps aside, left of it: the banner stands left of both.
    companion_at(Some((d.pixels, d.percent)));
    let right = d.pixels - px(448) + px(12);
    cards_at(&[
        [d.pixels - px(444), y, d.pixels, y + px(600)],
        [right - px(397), y, right, y + px(156)],
    ]);
    let beside = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    assert!(!beside.in_the_way() && beside.at[0] + px(WIDTH) <= right - px(397) + px(12));
    // Read before the card stepped aside: its old place in the corner pushes nothing on.
    let old = d.pixels - px(16) + px(12);
    cards_at(&[[old - px(397), y, old, y + px(156)]]);
    assert_eq!(banner_origin(WIDTH)[0], moved, "not pushed on to the card");
    companion_at(None);
    // Both a panel and a card further left, on the place beside it: left of both.
    panel_at(Some((x - 40, x + 300)));
    cards_at(&[[x - px(300), y, x - px(60), y + px(156)]]);
    assert!(banner_origin(WIDTH)[0] + px(WIDTH) < x - px(300) + px(12));
    panel_at(None);
    // Lower than a banner (the tray's menu): not in its way.
    cards_at(&[[card[0], y + px(500), card[2], y + px(800)]]);
    assert!(!b.in_the_way());
    cards_at(&[]);
    assert!(!card_in(0, d.pixels), "no card, every tip shows");
    assert!(next.in_the_way() && !b.in_the_way(), "back to its corner");
    // Only that program's panel: not our own menus, not Settings, not another app.
    let panel = Some("ModePickerV2.exe");
    assert!(companion_front(true, panel, false));
    assert!(!companion_front(true, panel, true) && !companion_front(false, panel, false));
    for other in [Some("GlassV2.exe"), Some("GlassV2Grab.exe"), None] {
        assert!(!companion_front(true, other, false), "{other:?}");
    }
    let width = include_str!("../../../modepicker/src/ui/panel.rs");
    assert!(
        width.contains("pub const W: u32 = 420;"),
        "as wide as ModePicker says"
    );
    let look = include_str!("../../../modepicker/src/ui/look.rs");
    assert!(look.contains(&format!("pub const OUTER: u32 = {COMPANION_EDGE};")));
    Ok(())
}
/// A card with others behind it leaves: its words at once, the edges behind it at the end.
fn edges_out(host: &Host, m: Motion) {
    if host.layer(STACK).is_ok() {
        let _ = host.transition(STACK, EDGES_OUT, true, m);
        // Everything on the card (`message_least`): logo, names, chips, and the lines by height.
        let line = (1usize << 55) + 10 * 4096;
        for id in (11..=21)
            .chain([code_chip::CODE + 10, when_chip::WHEN + 10])
            .chain(line..line + 4096)
        {
            if host.layer(id).is_ok() {
                let _ = host.transition(id, WORDS_OUT, true, m);
            }
        }
    }
}
impl<'a> Banner<'a> {
    /// A panel opened over it, or the one it stood beside closed: it lifts out and drops in
    /// again where it belongs now.
    fn in_the_way(&self) -> bool {
        !self.held
            && self.reply.is_none()
            && self.sending.is_none()
            && self.swipe.is_none()
            && banner_origin(WIDTH)[0] != self.at[0]
            && (over_banner(self.at[0]) || !over_banner(origin(WIDTH)[0]))
    }
    /// `behind`: it comes forward from the waiting edges behind this card, which is leaving,
    /// instead of dropping in.
    fn new(
        ui: &'a Ui,
        card: Card,
        o: &Options,
        edges: usize,
        behind: Option<&Surface<'a>>,
    ) -> Result<Self> {
        let at = banner_origin(WIDTH);
        let height = behind.and_then(|s| {
            let px = s.host.layer(1).ok()?.Size().ok()?.Y;
            Some((px / s.host.scale()).round() as u32)
        });
        let window = || stacked_window(banner_sized(ui, &card, false, height)?, edges);
        let mut tree = window()?;
        let tone = look(at, (WIDTH, tree.size().1));
        if tone != worn() {
            wear(tone);
            tree = window()?;
        }
        // Tests never show one on the screen.
        let percent = if cfg!(test) { 200 } else { 0 };
        let mut host = ui.host(Kind::Bar, &tree, percent, false)?;
        host.clip_root(false)?;
        host.place(at, 22., DROP_ROOM)?;
        let mut input = Input::default();
        input.viewport(&host, 0, host.layer(2).is_ok().then_some((2, 10)))?;
        let m = o.fresh("banner");
        if behind.is_some() && !m.instant && !o.fresh("banner_stack").instant {
            host.transition(1, FORWARD, false, m)?;
        } else {
            // Drop in from above on the bouncy spring while it fades up.
            host.arrive(
                1,
                [0., DROP],
                Motion {
                    preset: Preset::Bouncy,
                    ..m
                },
            )?;
            if !m.instant && !m.fade {
                host.transition(
                    1,
                    glass_ui::Appear {
                        scale: 1.,
                        ..glass_ui::Appear::ENTER
                    },
                    false,
                    m,
                )?;
            }
            if edges > 0 {
                // Not before the card they stand behind.
                let after = glass_ui::Appear {
                    delay: 250.,
                    scale: 1.,
                    ..glass_ui::Appear::ENTER
                };
                host.transition(STACK, after, false, m)?;
            }
        }
        if !cfg!(test) {
            host.show_inactive()?;
        }
        if let Some(old) = behind {
            // It lifts or slides away in front of the one that comes forward.
            let _ = old.host.show_inactive();
        }
        let card_ref = card.clone();
        Ok(Self {
            at,
            tone,
            surface: Surface {
                host,
                input,
                keys: vec![
                    10,
                    11,
                    12,
                    13,
                    14,
                    code_chip::CODE + 10,
                    when_chip::WHEN + 10,
                ],
            },
            card,
            until: Instant::now() + lasts(o, &card_ref),
            urgent: ringing(&card_ref),
            swipe: None,
            edges,
            height,
            held: false,
            updates: 0,
            deferred: None,
            reply: None,
            high: None,
            retry_requested: false,
            sending: None,
        })
    }
    /// Lay out its card and edges again, moving from where they are.
    fn rebuild(&mut self, ui: &Ui, hover: bool, o: &Options) -> Result<()> {
        let tree = banner_sized(ui, &self.card, hover, self.height)?;
        let tree = stacked_window(tree, self.edges)?;
        let Surface { host, input, .. } = &mut self.surface;
        host.animate_tree(tree, o.motion("banner"))?;
        input.viewport(host, 0, host.layer(2).is_ok().then_some((2, 10)))?;
        Ok(())
    }
    /// Its code was copied, or it is offered again.
    fn code(&mut self, ui: &Ui, o: &Options) -> Result<()> {
        if self.reply.is_none() && self.swipe.is_none() {
            wear(self.tone);
            self.rebuild(ui, self.held, o)?;
            code_chip::answer(&mut self.surface.host, 10, o.motion("banner"))?;
        }
        Ok(())
    }
    /// One more or one less waits behind it. Not under a reply, a send or a finger.
    fn stack(&mut self, ui: &Ui, edges: usize, o: &Options) -> Result<()> {
        if self.edges != edges
            && self.reply.is_none()
            && self.sending.is_none()
            && self.swipe.is_none()
        {
            wear(self.tone);
            self.edges = edges;
            self.rebuild(ui, self.held, o)?;
        }
        Ok(())
    }
    /// The card it came from behind is gone: its own height, and a picture of what lies there.
    fn settle(&mut self, ui: &Ui, o: &Options) -> Result<()> {
        if self.reply.is_none() && self.swipe.is_none() && self.height.take().is_some() {
            wear(self.tone);
            self.rebuild(ui, self.held, o)?;
        }
        Ok(())
    }
    fn send(&mut self, button: feed::actions::Button, text: String) {
        if self.sending.is_some() {
            return;
        }
        let app = self.card.app.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = preview::wake();
        self.sending = Some((Some(Instant::now() + Duration::from_secs(10)), rx));
        std::thread::spawn(move || {
            let ok = feed::actions::invoke(&app, button, text);
            let _ = tx.send(ok);
            wake();
        });
    }
    /// Swap the banner for its reply editor at the same place: the editor (a focusable
    /// window: the banner never takes focus) scales in from 0.96 while the banner fades
    /// out over it. Returns the old banner window with the end of its fade.
    fn edit(&mut self, ui: &'a Ui, i: usize, o: &Options) -> Result<(Surface<'a>, Done)> {
        let tree = reply_tree(ui, &self.card, "")?;
        let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
        host.place(self.at, 22., 0)?;
        let m = o.motion("banner");
        host.seed(1, 0.96, 0.)?;
        let focus = host.show_menu()?;
        host.transition(1, glass_ui::Appear::ENTER, false, m)?;
        let mut input = Input::default();
        input.separate_space();
        let mut old = std::mem::replace(
            &mut self.surface,
            Surface {
                host,
                input,
                keys: vec![11, 15],
            },
        );
        let fade = glass_ui::Appear {
            scale: 1.,
            ..glass_ui::Appear::EXIT
        };
        self.edges = 0;
        let done = old.host.batched(|h| {
            if h.layer(STACK).is_ok() {
                h.transition(STACK, fade, true, m)?;
            }
            h.transition(1, fade, true, m)
        })?;
        self.reply = Some((focus, i, String::new()));
        self.held = true;
        Ok((old, done))
    }
    /// Lift and fade out; the window goes when the compositor reports the lift ended.
    /// The reply editor (a focused popup) closes at once.
    fn leave(self, o: &Options) -> Option<(Surface<'a>, Done)> {
        let m = o.motion("banner");
        if m.instant || self.reply.is_some() {
            return None;
        }
        let mut surface = self.surface;
        let done = surface
            .host
            .batched(|h| {
                edges_out(h, m);
                h.transition(1, LIFT, true, m)
            })
            .ok()?;
        Some((surface, done))
    }
    /// The card follows the finger sideways (13; V1 Banner.Swipe).
    fn drag(&mut self, dx: i32, dy: i32) -> Result<()> {
        if self.reply.is_some() || self.swipe.is_none() && dx.abs() <= dy.abs() {
            return Ok(());
        }
        let scale = self.surface.host.scale();
        let pull = self.swipe.get_or_insert_with(list::Pull::new);
        let to = pull.to(dx as f32 / scale);
        self.surface.host.ease(
            1,
            "Offset.X",
            to * scale,
            0.,
            glass_ui::Curve::Linear,
            list::UNDER_FINGER,
        )?;
        Ok(())
    }
    /// Let go (`thrown`; a lost capture is not): far or fast enough and it flies off the
    /// screen with the finger's speed, returning what finishes; otherwise it settles back.
    #[allow(clippy::type_complexity)]
    fn let_go(&mut self, ui: &Ui, thrown: bool, o: &Options) -> Result<Option<Option<Done>>> {
        let Some(pull) = self.swipe.take() else {
            return Ok(None);
        };
        let m = o.motion("banner");
        let scale = self.surface.host.scale();
        if let Some(ms) = pull.fling().filter(|_| thrown) {
            let done = self.surface.host.batched(|h| {
                edges_out(h, m);
                let off = (WIDTH + EDGE) as f32 * scale;
                h.ease(1, "Offset.X", off, ms, glass_ui::Curve::Out, m)?;
                h.ease(1, "Opacity", 0., ms, glass_ui::Curve::Out, m)
            })?;
            return Ok(Some(Some(done)));
        }
        self.surface
            .host
            .ease(1, "Offset.X", 0., 260., glass_ui::Curve::Out, m)?;
        // Let go outside the card: no further leave comes to end the hover.
        let [x, y] = self.surface.input.position();
        let height = banner_tree(ui, &self.card, self.held)?.size().1;
        if x < 0. || y < 0. || x >= WIDTH as f32 || y >= height as f32 {
            self.hover(ui, false, o)?;
        }
        self.until = Instant::now() + self.stay(o);
        Ok(Some(None))
    }
    fn stay(&self, o: &Options) -> Duration {
        if self.urgent {
            Duration::from_secs(60)
        } else {
            lasts(o, &self.card)
        }
    }
    fn hover(&mut self, ui: &Ui, on: bool, o: &Options) -> Result<()> {
        if self.reply.is_some() || self.swipe.is_some() {
            return Ok(());
        }
        if self.held != on {
            self.held = on;
            if !on && let Some(latest) = self.deferred.take() {
                self.card = latest;
            }
            self.until = Instant::now() + self.stay(o);
            self.rebuild(ui, on, o)?;
        }
        Ok(())
    }
    /// A picker takes the pointer (B148): only what ends a hover, a press or a swipe is heard.
    fn under_picker(&mut self, ui: &Ui, ev: Event, o: &Options) -> Result<()> {
        wear(self.tone);
        match ev {
            Event::Hover(None) => self.hover(ui, false, o)?,
            Event::Release(_) | Event::Cancel => {
                // (its release is lost to the picker: the card settles back, never thrown)
                self.let_go(ui, false, o)?;
                self.hover(ui, false, o)?;
            }
            _ => {}
        }
        Ok(())
    }
}
/// B148: the leave and the release that come under a picker are not lost, or the banner
/// would be held for ever.
#[test]
fn a_banner_lets_go_under_a_picker() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let mut b = Banner::new(&ui, sample_card(feed::now()), &o, 0, None)?;
    b.hover(&ui, true, &o)?;
    b.under_picker(&ui, Event::Hover(None), &o)?;
    assert!(!b.held, "left");
    b.hover(&ui, true, &o)?;
    b.swipe = Some(list::Pull::new());
    b.under_picker(&ui, Event::Cancel, &o)?;
    assert!(!b.held && b.swipe.is_none(), "let go mid-swipe");
    Ok(())
}
fn open(card: &Card, live: bool) {
    if live && !card.app.is_empty() {
        let (id, app) = (card.id, card.app.clone());
        std::thread::spawn(move || {
            if !desktop::game_holds_screen()
                && !feed::actions::open(id, &app)
                && !desktop::game_holds_screen()
            {
                let _ = desktop::dock::launch(&desktop::dock::Identity::App(app));
            }
        });
    }
}
/// The Focus mode as the panel says it ("" off).
fn mode_name(mode: &str) -> &'static str {
    match mode {
        "dnd" => "Do Not Disturb",
        "work" => "Work",
        "gaming" => "Gaming",
        "sleep" => "Sleep",
        _ => "",
    }
}
fn clear_suppressed(queue: &mut VecDeque<Waiting>, suppressed: bool, showing: bool) {
    if suppressed || showing {
        queue.clear();
    }
}
fn protect_pending(
    o: &Options,
    center: &mut list::Center<'_>,
    queue: &mut VecDeque<Waiting>,
    banner: &mut Option<Banner<'_>>,
) {
    let waiting = queue.iter_mut().map(|(card, _)| card);
    for n in (center.cards.iter_mut())
        .chain(&mut center.kept)
        .chain(waiting)
    {
        o.protect(n)
    }
    if let Some(b) = banner
        && o.get("notify_preview") == "never"
        && (!b.card.body.is_empty() || b.card.title != "Notification" || !b.card.buttons.is_empty())
    {
        // Redact before the next draw. A newly private alert still gets its
        // generic banner. Unrelated writes leave an existing editor alone.
        o.protect(&mut b.card);
        queue.push_front((b.card.clone(), b.updates));
        *banner = None;
    }
    center.dirty = true;
}
/// ShareX can draw an inactive overlay over the foreground app. Check at startup,
/// on window events and before a delayed restack. While up, bound the wait even
/// when the overlay disappears without a foreground or destroy event.
#[derive(Default)]
pub(crate) struct Capture {
    pub(crate) active: bool,
    next: Option<Instant>,
}
impl Capture {
    pub(crate) fn update(&mut self, changed: bool, detect: impl FnOnce() -> bool) {
        if changed || self.wait().is_zero() {
            self.active = detect();
            // Inactive overlays can appear and disappear without a foreground
            // event. Bound recovery in both directions, even on a quiet desktop.
            self.next = Some(
                Instant::now()
                    + if self.active {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(1)
                    },
            );
        }
    }
    pub(crate) fn wait(&self) -> Duration {
        self.next.map_or(Duration::ZERO, |t| {
            t.saturating_duration_since(Instant::now())
        })
    }
}
/// B148: a picker holds the center loop before anything is hidden, built or shown.
#[test]
fn a_picker_holds_the_center() {
    let source = include_str!("mod.rs").replace("\r\n", "\n");
    let from = &source[source
        .find(concat!("desktop::capture_", "overlay,\n"))
        .expect("the look")..];
    let held = &from[..from.find(concat!("A rub over ", "the fog")).expect("next")];
    assert!(held.contains("if capture.active {") && held.contains("continue;"));
    assert!(held.contains("under_picker(") && held.contains("give_back_keys()"));
    for gone in ["hide", "unmount", "show", "tick"] {
        assert!(!held.contains(&format!(".{gone}(")), "{gone}");
    }
}
#[test]
fn capture_restores_without_a_foreground_change() {
    let mut picker = Capture::default();
    picker.update(false, || false);
    picker.update(false, || panic!("idle"));
    assert!(picker.wait() <= Duration::from_secs(1));
    picker.next = Some(Instant::now());
    picker.update(false, || true);
    assert!(picker.active && picker.wait() <= Duration::from_millis(100));
    picker.update(false, || panic!("no per-frame polling"));
    picker.next = Some(Instant::now());
    picker.update(false, || false);
    assert!(!picker.active);
    picker.update(true, || true);
    assert!(picker.active);
    picker.update(true, || false);
    assert!(!picker.active);
}

// The center owns effective Focus (including schedules and expiry). Pass
// only a known mode index to the bar, never user data or settings text.
static FOCUS_EVENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The mode in force now: its index in `FOCUS_MODES` plus one, 0 while Focus is off.
static FOCUS_NOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn focus_now() -> Option<usize> {
    FOCUS_NOW
        .load(std::sync::atomic::Ordering::Relaxed)
        .checked_sub(1)
}
pub(crate) fn take_focus_change() -> Option<&'static str> {
    let i = FOCUS_EVENT
        .swap(0, std::sync::atomic::Ordering::Relaxed)
        .checked_sub(1)?;
    Some(
        control_center::ui::FOCUS_MODES
            .get(i)
            .map_or("Focus off", |m| m.1),
    )
}
fn focus_change(last: &mut Option<usize>, mode: &str, suppressed: bool) -> Option<usize> {
    let modes = control_center::ui::FOCUS_MODES;
    let i = modes
        .iter()
        .position(|m| m.0 == mode)
        .unwrap_or(modes.len());
    let prior = last.replace(i);
    prior.filter(|&old| !suppressed && old != i).map(|_| i)
}
#[test]
fn only_new_visible_focus_changes_announce() {
    let mut last = None;
    assert_eq!(focus_change(&mut last, "", false), None);
    assert!(focus_change(&mut last, "work", false).is_some());
    assert_eq!(focus_change(&mut last, "work", false), None);
    assert!(focus_change(&mut last, "", false).is_some());
    assert_eq!(focus_change(&mut last, "gaming", true), None);
}
pub fn run(live: bool) -> Result<()> {
    let ui = Ui::new()?;
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let Some(mut watch) = preview::Watch::new()? else {
        return Ok(());
    };
    let events = WindowEvents::watch_changes()?;
    let mut generation = events.generation();
    let mut stacked = events.stacking();
    let mut capture = Capture::default();
    let mut fullscreen = Fullscreen::default();
    let changed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _settings = if live {
        let dirty = changed.clone();
        let wake = preview::wake();
        Options::path().parent().and_then(|dir| {
            preview::Changes::new(dir, move || {
                dirty.store(true, std::sync::atomic::Ordering::Release);
                wake();
            })
            .ok()
        })
    } else {
        None
    };
    let mut recheck = Instant::now();
    let mut o = Options::load(live);
    let mut prior_focus = None;
    let mut epoch = glass_ui::preferences_epoch();
    let mut tint = glass_sys::tint::generation();
    let mut tone = if live {
        current_finish()
    } else {
        (0xcccccc, 0xcccccc)
    };
    configure(&o, tone);
    let source = feed::Source::start(!live, preview::wake());
    let mut banner: Option<Banner<'_>> = None;
    let mut told = None;
    // Banners on their way out. One that waited behind comes forward meanwhile, others wait.
    let mut fading: Vec<(Surface<'_>, Done)> = Vec::new();
    let mut queue: VecDeque<Waiting> = VecDeque::new();
    // Keep only IDs so a privacy-redacted incoming call remains exempt on
    // later frames, even though its displayed text no longer identifies it.
    let mut calls = HashSet::new();
    let mut center = list::Center::default();
    let mut initial = true;
    // Windows' list has come once: a due reminder without its message can be judged.
    let mut listed = false;
    let mut after = AfterGame::default();
    // A game or full screen held the desktop on the last pass.
    let mut was_blocked = false;
    let mut current_day = feed::today();
    let mut minute = feed::now() / (60 * feed::SECOND);
    let mut cue = cue::Cue::default();
    let mut board = widgets::Board::new(live, &o)?;
    let mut gallery: Option<gallery::Gallery<'_>> = None;
    let agenda_rx = live.then(|| glass_sys::gcal_feed::start(preview::wake()));
    let mut agenda = cue::Agenda::default();
    if !live {
        agenda.update(cue::sample(feed::now()));
    }
    // In the shell the real bar opens these (clock, hot corner, desktop menu); no preview strip.
    let shell = preview::in_shell();
    let center_key = if shell {
        preview::listen("center")?
    } else {
        None
    };
    let widgets_key = if shell {
        preview::listen("widgets")?
    } else {
        None
    };
    // The island's timer ran out (V1 Countdown.Done): a banner, held while a game or a shared
    // screen hides banners, then shown (V1 waited for the game to end too).
    let timer_key = if shell {
        preview::listen("timer-done")?
    } else {
        None
    };
    let break_key = if shell {
        preview::listen("break-done")?
    } else {
        None
    };
    let sample_key = if shell {
        preview::listen("sample-banner")?
    } else {
        None
    };
    // Presenter mode switched: banners and widgets go or come back at once.
    let presenter_key = if shell {
        preview::listen("presenter")?
    } else {
        None
    };
    let mut timer_due = false;
    // The timer that is due was a focus session.
    let mut break_due = false;
    let away_wake = std::sync::Arc::new(preview::wake());
    wake_with(Box::new(preview::wake()));
    // The screen went off or came back (battery 1): one pass to rest or redraw the widgets.
    let _screen = live.then(|| glass_sys::screen::subscribe(preview::wake()));
    // The shell says when to rest the widgets and when to wake them (OLED care).
    let _rest = live.then(|| glass_sys::rest::subscribe(preview::wake()));
    // When a press outside closed the Notification Center: the clock's toggle for that same
    // press (it comes on the button's release) must not open it again.
    let mut away_at: Option<Instant> = None;
    let mut front = 0;
    while !watch.stopped() {
        watch_companion(&mut front);
        let nc = (center.surface.as_ref())
            .filter(|_| center.showing && live)
            .map(|s| s.host.hwnd().0 as isize);
        let w = away_wake.clone();
        glass_sys::click_away::watch(nc, move || w());
        let mut hosts = Vec::new();
        if let Some(b) = &mut banner {
            hosts.push(b.surface.parts());
        }
        let nc_index = hosts.len();
        if center.showing
            && let Some(s) = &mut center.surface
        {
            hosts.push(s.parts())
        }
        let cue_index = hosts.len();
        if let Some(c) = &mut cue.surface {
            hosts.push(c.parts())
        }
        let gallery_index = hosts.len();
        if let Some(g) = &mut gallery {
            hosts.push(g.s.parts());
        }
        let board_index = hosts.len();
        hosts.extend(board.parts());
        let mut event = Input::pump(&mut hosts)?;
        drop(hosts);
        let current = events.generation();
        let windows_changed = current != generation;
        if was_blocked {
            capture.active = false;
        } else {
            capture.update(
                windows_changed || board.restack_due() || board.visibility_due(),
                desktop::capture_overlay,
            );
        }
        // A picker is up: panels, banners and widgets stay as they are until it closes
        // (B148). Arriving toasts, a timer and a break wait; nothing is shown or raised.
        if capture.active {
            // The picker takes the pointer and the release: hovers end, and what is in the
            // hand is put back, never acted on.
            if let Some((i, ev @ (Event::Hover(None) | Event::Release(_) | Event::Cancel))) = event
            {
                let ev = if matches!(ev, Event::Release(_)) {
                    Event::Cancel
                } else {
                    ev
                };
                if i < nc_index {
                    if let Some(b) = &mut banner {
                        b.under_picker(&ui, ev, &o)?;
                    }
                } else if i == nc_index && center.showing {
                    center.event(ev, &source, &mut o, live)?;
                } else if i >= board_index {
                    board.event(i - board_index, ev, &agenda);
                }
            }
            // And Esc is the picker's: a panel or reply in front hands the keyboard back.
            center.give_back_keys();
            if let Some((focus, ..)) = banner.as_ref().and_then(|b| b.reply.as_ref()) {
                focus.give_back();
            }
            // A panel asked for under a picker is dropped, never opened after it.
            for k in [&center_key, &widgets_key].into_iter().flatten() {
                k.requested();
            }
            // (No handles: a signal left set would spin the loop.)
            Input::wait_events(None, &[], capture.wait())?;
            continue;
        }
        // A rub over the fog: nothing else is looked at for a move.
        if let Some((i, Event::Move(_))) = event
            && i == nc_index
            && center.showing
            && !windows_changed
        {
            center.wipe();
            continue;
        }
        // Mouse capture delivers a burst of moves. Do not poll the entire desktop,
        // rebuild the agenda or wait on unrelated surfaces for each move.
        if let Some((i, ev @ Event::Drag(..))) = event
            && !windows_changed
            && i >= board_index
            && i < board_index + board.hosts.len()
        {
            board.event(i - board_index, ev, &agenda);
            board.drag_preview(&ui);
            continue;
        }
        watch.changed();
        if windows_changed {
            generation = current;
            // Only a raise, minimise or cloak (Show Desktop) can move the widgets' place; a
            // window that merely came, went or was renamed cannot.
            if std::mem::replace(&mut stacked, events.stacking()) != events.stacking() {
                board.restack_soon();
            }
            if let Ok(mut old) = CARDS_OLD.lock() {
                *old = true;
            }
        }
        let mut repaint = false;
        // The Glass slider moved (the CC's drag wakes this loop with WM_NULL).
        if tint != glass_sys::tint::generation() {
            tint = glass_sys::tint::generation();
            repaint = true;
        }
        if live && epoch != glass_ui::preferences_epoch() {
            epoch = glass_ui::preferences_epoch();
            let next = current_finish();
            repaint |= next != tone;
            tone = next;
        }
        if live
            && (changed.swap(false, std::sync::atomic::Ordering::AcqRel)
                || Instant::now() >= recheck)
        {
            recheck = Instant::now() + Duration::from_secs(60);
            o.refocus();
            let style = o.widget_style();
            if o.reload(Options::path()) {
                when_chip::rows(o.later());
                center.dirty = true;
                repaint |= style != o.widget_style();
                board.data.player.reload(&o, false);
                // A reminder added elsewhere (Spotlight) must not wait for the 5-minute feed.
                board.sync_reminders(&mut agenda);
                protect_pending(&o, &mut center, &mut queue, &mut banner);
            }
            let next = current_finish();
            repaint |= tone != next;
            tone = next;
        }
        if repaint {
            configure(&o, tone);
            board.dirty = true;
            center.dirty = true;
            center.clear_air(&o);
            cue.invalidate();
            if let (Some(tone), Some(s)) = (&mut center.tone, &center.surface) {
                *tone = crate::draw::still_tone(&s.host, *tone);
            }
            if let Some(b) = &mut banner {
                b.tone = crate::draw::still_tone(&b.surface.host, b.tone);
                wear(b.tone);
                let n = if let Some((_, _, draft)) = &b.reply {
                    reply_view(
                        &ui,
                        &b.card,
                        draft,
                        if b.sending.is_some() {
                            "Sending"
                        } else {
                            "Send"
                        },
                    )?
                } else {
                    banner_window(&ui, &b.card, b.held, b.edges)?
                };
                b.surface.host.set_tree(n)?;
            }
        }
        // A failed window query (e.g. the front window closing) holds banners this pass instead of ending the loop.
        let blocked = fullscreen.active(&o.games).unwrap_or(true);
        was_blocked = blocked;
        if blocked {
            center.hide();
            center.unmount();
            cue = cue::Cue::default();
            event = None;
        }
        let at = feed::now();
        if let Some(rx) = &agenda_rx
            && let Ok(items) = rx.try_recv()
        {
            agenda.update(items);
            board.reload(&mut agenda);
        }
        let prior = (live
            && matches!(
                event,
                Some((
                    _,
                    Event::Release(_) | Event::Context(_) | Event::Activate(_)
                ))
            ))
        .then(|| board.saved.clone());
        if let Some((i, ev)) = event
            && i >= board_index
        {
            board.event(i - board_index, ev, &agenda);
            event = None;
        }
        board.apply(&mut agenda);
        // (Taken every pass: left set, it would keep this loop from ever sleeping.)
        if let Some(k) = &presenter_key {
            k.requested();
        }
        glass_sys::presenter::expire();
        let presenting = glass_sys::presenter::active();
        let hidden = blocked || feed::sharing() || presenting;
        if let Some(g) = &mut gallery {
            let e = if matches!(event,Some((i,_)) if i==gallery_index) {
                event.take().map(|v| v.1)
            } else {
                None
            };
            if hidden || !g.update(&ui, &mut board, &agenda, &o, e)? {
                gallery = None;
                board.edit = false;
                board.dirty = true;
            }
        }
        if prior.is_some_and(|v| v != board.saved) {
            Options::save("desktop_layout", &widgets::encode(&board.saved));
        }
        // Alt+Tab, Win or another window took the focus it opened with (Escape is its Close).
        // A press anywhere outside it (an app, the desktop, the bar's empty gaps) closes it.
        let (hide, away) = leaves(
            center.showing,
            center.lost(),
            glass_sys::click_away::pressed(),
        );
        if hide {
            center.hide();
        }
        if away {
            away_at = Some(Instant::now());
        }
        // (usize::MAX: a press from another shell part, handled as the strip's own.)
        if center_key.as_ref().is_some_and(|k| k.requested()) {
            if away_at.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
                event = Some((usize::MAX, Event::Activate(0)));
            }
        } else if std::mem::take(&mut board.open_gallery)
            || widgets_key.as_ref().is_some_and(|k| k.requested())
        {
            event = Some((usize::MAX, Event::Activate(16)));
        }
        if let Some((i, ev)) = event
            && (i == cue_index || i == usize::MAX)
        {
            if let Event::Activate(key) = ev {
                if blocked || (key == 16 && hidden) {
                    board.tick(&ui, &o, &agenda, true)?;
                    continue;
                }
                if key != 16 && gallery.take().is_some() {
                    board.edit = false;
                    board.dirty = true;
                }
                if key == 16 && !hidden {
                    center.hide();
                    if gallery.is_none() {
                        gallery = Some(gallery::Gallery::open(&ui, &board, &agenda, &o)?);
                    } else {
                        gallery = None;
                        board.edit = false;
                        board.dirty = true;
                    }
                } else if key == 82
                    && live
                    && let Some(item) = agenda.upcoming(at)
                    && item.join.is_some()
                {
                    glass_sys::agenda::join(item);
                } else if center.showing {
                    center.hide()
                } else {
                    center.show(&ui, &o)?;
                }
            }
            event = None;
        }
        if let Some((index, ev)) = event
            && index == nc_index
            && center.showing
        {
            let was = o.dnd;
            center.event(ev, &source, &mut o, live)?;
            if live && was != o.dnd {
                if o.dnd {
                    o.focus_mode.clear();
                }
                save_focus(if o.dnd { "dnd" } else { &o.focus_mode });
                o.own_at = Some(std::time::SystemTime::now());
            }
            event = None;
        }
        board.gallery(gallery.is_some());
        board.rest(live && glass_sys::screen::off());
        board.tick(&ui, &o, &agenda, hidden)?;
        let today = feed::today();
        let now_minute = at / (60 * feed::SECOND);
        if current_day != today || minute != now_minute {
            minute = now_minute;
            current_day = today;
            center.dirty = true;
        }
        if o.dnd && o.chosen(blocked).is_empty() {
            o.dnd = false;
            center.dirty = true;
        }
        let suppressed = hidden || live && !feed::available();
        // "After my game": watched only while such a row waits.
        let waiting_for_game = live && o.waits_for_a_game();
        let front = (waiting_for_game
            && is_game(desktop::game_foreground_with(&o.games), blocked, || {
                fullscreen.kind(&o.games)
            }))
        .then(front_window)
        .flatten();
        if after.step(waiting_for_game, front, still_there, Instant::now()) {
            o.after_game(at, live);
            center.dirty = true;
        }
        // "Remind me" came due (38): shown again; Focus and pause hold it like any banner.
        let mut ring = false;
        let mode = o.active_mode(blocked).to_owned();
        let mode = mode.as_str();
        let can_show = !suppressed && !center.showing;
        for card in o.take_due(&center.cards, &center.kept, at, listed, can_show) {
            if o.paused(&card.app, at).is_none()
                && o.allowed(mode, &card)
                && queue.len() < 32
                && !queue.iter().any(|q| q.0.id == card.id)
            {
                queue.push_back((card, 0));
                center.dirty = true;
                ring = true;
            }
        }
        if live && preview::in_shell() {
            let was = prior_focus;
            let news = focus_change(&mut prior_focus, mode, hidden);
            // The bar's icon follows every change, also the first read and one made while
            // hidden; only news is announced on the island.
            if prior_focus != was {
                let on = control_center::ui::FOCUS_MODES
                    .iter()
                    .position(|m| m.0 == mode);
                FOCUS_NOW.store(
                    on.map_or(0, |i| i + 1),
                    std::sync::atomic::Ordering::Relaxed,
                );
                if let Some(i) = news {
                    FOCUS_EVENT.store(i + 1, std::sync::atomic::Ordering::Relaxed);
                }
                let _ = preview::ask("focus-change");
            }
        }
        // Settings' "show a sample banner" (128): the same gates as a real one.
        if sample_key.as_ref().is_some_and(|k| k.requested()) && !suppressed && queue.len() < 32 {
            let mut card = sample_card(at);
            if o.paused(&card.app, at).is_none() && o.allowed(mode, &card) {
                o.protect(&mut card);
                queue.push_back((card, 0));
                ring = true;
            }
        }
        if !mode.is_empty() {
            queue.retain(|(c, _)| calls.contains(&c.id) || o.allowed(mode, c));
            if banner.as_ref().is_some_and(|b| {
                let allowed = calls.contains(&b.card.id) || o.allowed(mode, &b.card);
                focus_drops(b.reply.is_some(), allowed)
            }) {
                banner = None;
            }
        }
        for (key, rest) in [(&timer_key, false), (&break_key, true)] {
            if key.as_ref().is_some_and(|k| k.requested()) {
                (timer_due, break_due) = (true, rest);
            }
        }
        for mut batch in source.rx.try_iter() {
            calls.clear();
            for n in &mut batch.cards {
                if incoming(n) {
                    calls.insert(n.id);
                }
                o.protect(n)
            }
            let mut fresh = batch.fresh;
            if !live && initial {
                initial = false;
                fresh.extend(batch.cards.first().cloned())
            }
            for mut card in in_order(fresh) {
                if live && desktop::game_holds_screen() {
                    center.played.insert(card.id);
                }
                if !o.allowed(mode, &card) {
                    center.held.insert(card.id);
                    continue;
                }
                o.protect(&mut card);
                // Pause delivery only. The original batch still reaches the inbox.
                if suppressed || o.paused(&card.app, at).is_some() {
                    continue;
                }
                ring |= deliver(&ui, &o, &mut banner, &mut queue, card, &calls)?;
            }
            // A toast Windows took back (a call that ended) takes its banner along (V1 L115).
            // (One with a reminder stays: he still wants this message.)
            if banner.as_ref().is_some_and(|b| {
                taken_back(b.reply.is_some(), &b.card, &batch.cards)
                    && !o.later().iter().any(|r| r.0 == b.card.id)
            }) {
                fading.extend(banner.take().and_then(|b| b.leave(&o)));
            }
            listed |= !batch.denied;
            center.sync(batch.cards, batch.denied);
            if initial && !hidden && batch.denied {
                center.show(&ui, &o)?;
                // Opened by itself: it must not take the keyboard from what is being typed.
                center.focus = None;
                initial = false
            }
        }
        center.focus_mode(mode_name(mode));
        clear_suppressed(&mut queue, suppressed, center.showing);
        if suppressed || center.showing || gallery.is_some() {
            banner = None;
            fading.clear();
        }
        if let Some(b) = &mut banner {
            b.stack(&ui, waiting(&queue, &o, at), &o)?;
        }
        if let Some(b) = &mut banner
            && let Some((deadline, rx)) = b.sending.as_mut()
        {
            wear(b.tone);
            match rx.try_recv() {
                Ok(true) => fading.extend(banner.take().and_then(|b| b.leave(&o))),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if deadline.is_some_and(|t| Instant::now() >= t) {
                        *deadline = None;
                        if let Some((_, _, text)) = &b.reply {
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Retry", &o)?;
                        }
                    }
                }
                _ => {
                    b.sending = None;
                    if b.retry_requested
                        && let Some((_, i, text)) = &b.reply
                    {
                        b.retry_requested = false;
                        b.send(b.card.buttons[*i].clone(), text.clone());
                    } else if let Some((_, _, text)) = &b.reply {
                        reply_status(&ui, &mut b.surface.host, &b.card, text, "Retry", &o)?;
                    }
                }
            }
        }
        if matches!(event, Some((0, Event::Character(13))))
            && banner.as_ref().is_some_and(|b| b.reply.is_some())
        {
            event = Some((0, Event::Activate(15)));
        }

        if let Some(id) = code_chip::over() {
            center.code(id);
            if let Some(b) = banner.as_mut().filter(|b| b.card.id == id) {
                b.code(&ui, &o)?;
            }
        }
        if let Some(b) = &mut banner {
            wear(b.tone);
            match event {
                _ if b.reply.as_ref().is_some_and(|(f, _, _)| f.lost()) => banner = None,
                Some((0, Event::Character(c))) => {
                    if b.sending.is_none()
                        && let Some((_, _, s)) = &mut b.reply
                    {
                        type_unit(s, &mut b.high, c);
                        b.surface.host.set_tree(reply_tree(&ui, &b.card, s)?)?;
                    }
                }
                Some((0, Event::Hover(id))) => b.hover(&ui, id.is_some(), &o)?,
                Some((0, Event::Drag(_, dx, dy))) => b.drag(dx, dy)?,
                Some((0, ev @ (Event::Release(_) | Event::Cancel))) if b.swipe.is_some() => {
                    if let Some(Some(done)) = b.let_go(&ui, matches!(ev, Event::Release(_)), &o)? {
                        fading.extend(banner.take().map(|b| (b.surface, done)));
                    }
                }
                Some((0, Event::Wheel(_, delta))) => {
                    if let Some(scroll) = b.surface.input.scroller() {
                        scroll.wheel(
                            delta as i32,
                            delta % 120 != 0,
                            b.surface.host.scale(),
                            o.motion("scroll"),
                        )?;
                    }
                }
                Some((0, Event::Activate(id))) if id == code_chip::CODE + 10 => {
                    // The card stays: the code may be needed a second time.
                    if code_chip::press(&b.card, |c| !live || glass_sys::login_code::copy(c)) {
                        b.code(&ui, &o)?;
                    }
                }
                Some((0, Event::Activate(id))) if id == when_chip::WHEN + 10 => {
                    // The card stays and the message is not opened.
                    if when_chip::press(&mut center, &mut o, &b.card, at, live) {
                        b.rebuild(&ui, b.held, &o)?;
                        when_chip::answer(&mut b.surface.host, 10, o.motion("banner"))?;
                    }
                }
                Some((0, Event::Activate(id))) => {
                    if id == 10 {
                        if b.card.app.is_empty()
                            && live
                            && let Some(item) = agenda
                                .items
                                .iter()
                                .find(|e| Id(e.id as u32, e.start) == b.card.id)
                        {
                            glass_sys::agenda::join(item);
                        } else {
                            open(&b.card, live)
                        }
                    }
                    if (12..=14).contains(&id)
                        && (!(b.held || b.urgent) || b.reply.is_some() || b.sending.is_some())
                    {
                        continue;
                    }
                    if id == 14 {
                        if advance_actions(&mut b.card) {
                            b.rebuild(&ui, true, &o)?;
                        }
                        continue;
                    }
                    if (12..=13).contains(&id)
                        && let Some(action) = b.card.buttons.get(id - 12).cloned()
                    {
                        if action.opens_chat() {
                            open(&b.card, live);
                            fading.extend(banner.take().and_then(|b| b.leave(&o)));
                            continue;
                        }
                        if action.input.is_some() {
                            match b.edit(&ui, id - 12, &o) {
                                Ok(old) => fading.push(old),
                                Err(_) => banner = None,
                            }
                            continue;
                        }
                        if live {
                            b.send(action, String::new());
                            continue;
                        }
                    }
                    if id == 15
                        && let Some((_, i, text)) = &b.reply
                    {
                        // A timeout doesn't imply rejection. Queue a single retry
                        // only if the original invocation eventually fails.
                        if matches!(b.sending, Some((None, _))) && !b.retry_requested {
                            b.retry_requested = true;
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Pending", &o)?;
                        }
                        if text.trim().is_empty() || b.sending.is_some() {
                            continue;
                        }
                        if live && b.sending.is_none() {
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Sending", &o)?;
                            b.send(b.card.buttons[*i].clone(), text.clone());
                            continue;
                        }
                    }
                    fading.extend(banner.take().and_then(|b| b.leave(&o)));
                }
                Some((0, Event::Close)) => fading.extend(banner.take().and_then(|b| b.leave(&o))),
                _ if !b.held && b.swipe.is_none() && Instant::now() >= b.until => {
                    fading.extend(banner.take().and_then(|b| b.leave(&o)))
                }
                _ => {}
            }
        }
        if let Some(mut b) = banner.take_if(|b| b.in_the_way()) {
            // It drops in again somewhere else: no edges may stay here.
            b.stack(&ui, 0, &o)?;
            queue.push_front((b.card.clone(), b.updates));
            fading.extend(b.leave(&o));
        }
        fading.retain(|(_, done)| !done.finished());
        let behind = (fading.last().map(|(old, _)| old)).filter(|old| {
            // With its motion off the next one drops in from above: not through this one. Reduce
            // motion crossfades without a delay, so there it waits until this one is gone.
            let m = o.fresh("banner_stack");
            banner.is_none() && old.host.layer(STACK).is_ok() && !m.instant && !m.fade
        });
        // Local clocks do not depend on the Windows notification listener.
        // Leave them pending until the desktop can actually present a card.
        if banner.is_none()
            && (fading.is_empty() || behind.is_some())
            && !center.showing
            && !center.leaving()
            && gallery.is_none()
            && !suppressed
        {
            let mut pending = if timer_due || mode == "dnd" {
                Vec::new()
            } else {
                agenda.pending(at)
            };
            if !fading.is_empty() && (timer_due || !pending.is_empty()) {
                // These drop in from above: not before the last one is out of the way.
            } else if timer_due {
                let edges = waiting(&queue, &o, at);
                let card = if break_due { break_card } else { timer_card }(at);
                banner = Some(Banner::new(&ui, card, &o, edges, None)?);
                timer_due = false;
                ring = true;
            } else if !pending.is_empty() {
                let mut card = pending[0].2.clone();
                if pending[0].1 {
                    pending.retain(|item| item.1);
                    if pending.len() > 1 {
                        let n = std::sync::Arc::make_mut(&mut card);
                        n.title = format!("{} reminders due", pending.len());
                        n.body = "Open Reminders to review".into();
                    }
                } else {
                    pending.truncate(1);
                }
                o.protect(&mut card);
                let edges = waiting(&queue, &o, at);
                banner = Some(Banner::new(&ui, card, &o, edges, None)?);
                ring = true;
                let ids: Vec<_> = pending.iter().map(|item| item.0).collect();
                agenda.acknowledge(ids.iter().copied());
                if live
                    && pending[0].1
                    && let Some(dir) = board.store.clone()
                {
                    let _ = std::thread::Builder::new()
                        .name("reminder-told".into())
                        .spawn(move || {
                            for _ in 0..3 {
                                if reminders::acknowledge(&dir, &ids).is_ok() {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(120));
                            }
                        });
                }
            } else {
                while let Some((card, updates)) = queue.pop_front() {
                    if o.paused(&card.app, at).is_none() {
                        let call = calls.contains(&card.id);
                        let edges = waiting(&queue, &o, at);
                        // A due reminder is done once its banner is really made.
                        o.shown(card.id, at, live);
                        let mut b = Banner::new(&ui, card, &o, edges, behind)?;
                        b.updates = updates;
                        if call {
                            // Its text may be hidden (privacy): it is still a call.
                            b.urgent = true;
                            b.until = Instant::now() + b.stay(&o);
                        }
                        banner = Some(b);
                        break;
                    }
                }
            }
        }
        if fading.is_empty()
            && let Some(b) = &mut banner
        {
            b.settle(&ui, &o)?;
        }
        if !hidden && !shell {
            wear(Tone::windows());
            cue.update(&ui, &o, center.cards.len(), agenda.next(at), ring)?;
        }
        banner_at(banner.as_ref().map(|b| b.at[0]));
        if arrived(&mut told, banner.as_ref().map(|b| (b.card.id, b.updates))) && live {
            let _ = preview::ask("lid-notice");
        }
        let wait = banner
            .as_ref()
            .filter(|b| !b.held && b.swipe.is_none())
            .map_or(Duration::from_secs(60), |b| {
                b.until.saturating_duration_since(Instant::now())
            });
        let wait = wait
            .min(banner.as_ref().and_then(|b| b.sending.as_ref()).map_or(
                Duration::from_secs(60),
                |(end, _)| {
                    end.map_or(Duration::from_secs(60), |t| {
                        t.saturating_duration_since(Instant::now())
                    })
                },
            ))
            .min(
                gallery
                    .as_ref()
                    .map_or(Duration::from_secs(60), |g| g.wait()),
            )
            .min(
                (fading.iter().map(|(_, done)| done.left()).min())
                    .unwrap_or(Duration::from_secs(60)),
            )
            .min(center.tick(&ui, &o)?)
            .min(code_chip::left().unwrap_or(Duration::from_secs(60)))
            .min(o.next_due(at))
            .min(capture_wait(
                &capture,
                blocked,
                live && glass_sys::screen::off(),
            ))
            .min(
                after
                    .wait(Instant::now())
                    .unwrap_or(Duration::from_secs(60)),
            )
            .min(board.wait())
            .min(agenda.wait(at))
            .min(crate::live::clock(false).1);
        if event.is_none() {
            let mut handles = vec![watch.handle()];
            handles.extend(
                [
                    &center_key,
                    &presenter_key,
                    &widgets_key,
                    &timer_key,
                    &break_key,
                    &sample_key,
                ]
                .into_iter()
                .flatten()
                .map(|k| k.signals()[0]),
            );
            Input::wait_events(banner.as_ref().map(|b| &b.surface.host), &handles, wait)?;
        }
    }
    Ok(())
}
/// A banner came on screen, or the one there got newer words. (No text, no app: only that.)
fn arrived<T: PartialEq + Copy>(told: &mut Option<T>, now: Option<T>) -> bool {
    let fresh = now.is_some() && now != *told;
    *told = now;
    fresh
}
#[test]
fn each_banner_is_told_once() {
    let mut told = None;
    let steps = [
        None,
        Some((1, 0)),
        Some((1, 0)),
        Some((1, 1)),
        Some((2, 0)),
        None,
        Some((2, 0)),
    ];
    let heard = steps.map(|now| arrived(&mut told, now));
    assert_eq!(heard, [false, true, false, true, true, false, true]);
}
fn picture(ui: &Ui, name: &str, tree: &Node) -> Result<()> {
    let (w, h) = tree.size();
    glass_ui::diagnostics::png(
        Path::new(&format!("nc-{name}.png")),
        w * 2,
        h * 2,
        ui.offscreen(tree, 200)?,
    )?;
    Ok(())
}
/// Only self-contained synthetic scenes in this process are eligible for capture.
pub fn comparison(ui: &Ui, bg: u32, m: Material) -> Result<Vec<(&'static str, Node)>> {
    FINISH.set((m.wash, m.frosted, bg));
    let mut c = list::Center::default();
    c.sync(feed::fixtures(36, feed::now()), false);
    let o = Options::default();
    let a = cue::Agenda::default();
    let d = widgets::Data::fixture();
    Ok(vec![
        ("center", c.frame_for_proof(ui, &o)?),
        ("banner", banner_tree(ui, &c.cards[0], true)?),
        (
            "widget",
            widgets::tile(
                ui,
                grid::Tile {
                    kind: 3,
                    size: 1,
                    x: 0,
                    y: 0,
                },
                &d,
                &a,
                false,
                false,
            )?,
        ),
        ("gallery", gallery::preview(ui, &d, &a)?),
    ])
}
pub fn materials() -> Result<()> {
    use glass_ui::diagnostics::{Observer, last_input};
    let tick = last_input()?;
    let ui = Ui::new_proof()?;
    let mut full = Fullscreen::default();
    let mut a = cue::Agenda::default();
    a.update(cue::sample(feed::now()));
    let d = widgets::Data::fixture();
    let mut c = list::Center::default();
    c.sync(feed::fixtures(65, feed::now()), false);
    let mut o = Options::default();
    for (name, base, tint, style) in [
        ("bright", 0xfff7eacc, "clear", "clear"),
        ("dark", 0xff182233, "clear", "clear"),
        ("striped", 0xffc6abff, "rose", "frosted"),
    ] {
        o.values.insert("glass_colour".into(), tint.into());
        o.values.insert("glass_material".into(), style.into());
        configure(&o, (base, base));
        for (label, surface) in [
            ("center", c.frame_for_proof(&ui, &o)?),
            ("banner", banner_tree(&ui, &c.cards[0], true)?),
            ("gallery", gallery::preview(&ui, &d, &a)?),
            (
                "widget",
                widgets::tile(
                    &ui,
                    grid::Tile {
                        kind: 3,
                        size: 1,
                        x: 0,
                        y: 0,
                    },
                    &d,
                    &a,
                    false,
                    false,
                )?,
            ),
        ] {
            if last_input()? != tick || full.active(&[])? {
                return Err("interrupted".into());
            }
            let (w, h) = surface.size();
            let (w, h) = (w + 48, h + 48);
            let mut children = vec![];
            for x in (0..w).step_by(42) {
                let color = if name == "striped" {
                    [base, 0xff39619b, 0xfffcb6a0, 0xff7bc5d1][x as usize / 42 % 4]
                } else {
                    base
                };
                children.push((x, 0, rect((w - x).min(42), h, color, 0.)?));
            }
            children.push((24, 24, surface));
            let tree = Node::leaf(w, h, Paint::Empty)?
                .transparent()
                .with_children(children)?;
            let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
            host.place(origin(w), 0., 0)?;
            host.show_inactive()?;
            let settle = Instant::now();
            while settle.elapsed() < Duration::from_millis(250) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(12))?;
            }
            let mut observer = Observer::new(&host)?;
            let path = format!("nc-{name}-{label}.png");
            let mut saved = false;
            for i in 0..80 {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(14))?;
                if last_input()? != tick || full.active(&[])? {
                    return Err("interrupted".into());
                }
                if i >= 16 && observer.save_fixture(Path::new(&path))? {
                    saved = true;
                    break;
                }
            }
            if !saved {
                return Err("capture stalled".into());
            }
        }
    }
    Ok(())
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let card = &feed::fixtures(1, feed::now())[0];
    picture(
        &ui,
        "reply",
        &reply_tree(&ui, card, "The lake photo looks good.")?,
    )?;
    picture(&ui, "banner", &banner_tree(&ui, card, true)?)?;
    list::pictures(&ui, &o)?;
    cue::picture_test(&ui, &o)?;
    widgets::pictures(&ui)?;
    gallery::pictures(&ui)?;
    Ok(())
}
#[test]
fn reload_holds_banner() -> Result<()> {
    let path = std::env::temp_dir().join(format!("glass-r16-{}.txt", std::process::id()));
    std::fs::write(&path, "dnd=0")?;
    let mut o = Options::default();
    assert!(o.reload(&path) && !o.focus(false));
    assert!(!o.reload(&path));
    let mut center = list::Center::default();
    center.showing = true;
    let mut queue: VecDeque<_> = (feed::fixtures(2, feed::now()).into_iter())
        .map(|c| (c, 0))
        .collect();
    let style = o.widget_style();
    std::fs::write(&path, "dnd=0\ncc_layout=sample")?;
    assert!(o.reload(&path));
    protect_pending(&o, &mut center, &mut queue, &mut None);
    assert!(center.showing && queue.len() == 2 && !queue[0].0.body.is_empty());
    clear_suppressed(&mut queue, false, center.showing);
    assert!(queue.is_empty());
    assert_eq!(style, o.widget_style());
    o.values.insert("glass_colour".into(), "rose".into());
    assert_ne!(style, o.widget_style());
    std::fs::write(&path, "dnd=1\nnotify_preview=never")?;
    assert!(o.reload(&path) && o.focus(false) && !o.dnd);
    // Control Center's Focus (its own file, newer) wins over the shared file, and survives a reload.
    let later = |o: &Options| o.modified.map(|m| m.0 + Duration::from_secs(1));
    o.dnd = true;
    std::fs::write(&path, "dnd=0")?;
    assert!(o.reload(&path));
    o.own_at = later(&o);
    assert!(o.focus(false));
    o.dnd = false;
    o.focus_mode = "work".into();
    std::fs::write(&path, "dnd=0\nbanner_secs=4")?;
    assert!(o.reload(&path) && o.focus(false));
    o.focus_mode.clear();
    assert!(!o.focus(false));
    // Settings turned Focus on later (shared file newer): that wins, so CC and Settings agree.
    o.focus_mode = "work".into();
    std::fs::write(&path, "dnd=0\nfocus=sleep")?;
    assert!(o.reload(&path));
    o.own_at = o.modified.map(|m| m.0 - Duration::from_secs(1));
    assert_eq!(o.chosen(false), "sleep");
    // V1's imported state (Gaming that a game turned on) holds banners only while a game runs.
    std::fs::write(
        &path,
        "dnd=0\nfocus=gaming\nfocus_auto=game\nfocus_sched_gaming=0",
    )?;
    assert!(o.reload(&path));
    o.own_at = None;
    assert!(!o.focus(false) && o.focus(true));
    assert_eq!(o.chosen(false), "");
    // Picked by hand (no auto source) it stays on.
    std::fs::write(
        &path,
        "dnd=0\nfocus=gaming\nfocus_auto=\nfocus_sched_gaming=0",
    )?;
    assert!(o.reload(&path) && o.focus(false));
    std::fs::remove_file(path)?;
    Ok(())
}
#[test]
fn private_preview_hides_title_and_body() {
    let mut n = feed::fixtures(1, feed::now()).remove(0);
    let mut o = Options::default();
    o.values.insert("notify_preview".into(), "never".into());
    o.protect(&mut n);
    assert!(n.title == "Notification" && n.body.is_empty() && !n.app.is_empty());
}
#[test]
fn overnight_and_wrap() -> Result<()> {
    assert!(schedule("1|1000000|1380|360", 1, 50));
    assert!(!schedule("1|1000000|1380|360", 1, 360));
    let ui = Ui::new_proof()?;
    let n = &feed::fixtures(1, feed::now())[0];
    let a = banner_tree(&ui, n, false)?;
    let b = banner_tree(&ui, n, true)?;
    assert_eq!(b.size().1 - a.size().1, 34);
    assert_eq!(lines(&ui, "First\nSecond", 13., 280, WHITE, 3)?.0.len(), 2);
    assert_eq!(lines(&ui, &"W".repeat(100), 13., 280, WHITE, 3)?.0.len(), 3);
    Ok(())
}
#[test]
fn banner_drops_with_room_and_lifts_out_in_250_ms() -> Result<()> {
    let ui = Ui::new_proof()?;
    let n = &feed::fixtures(1, feed::now())[0];
    let w = banner_window(&ui, n, false, 0)?;
    // No clear strip: the overshoot room is the unclipped window margin.
    assert_eq!(w.size().1, banner_tree(&ui, n, false)?.size().1);
    assert_eq!((DROP, DROP_ROOM), (-56., 4));
    assert_eq!((LIFT.ms, LIFT.offset), (250., [0., -24.]));
    // The lift's end comes from the compositor, not a timer.
    let mut host = ui.host(Kind::Bar, &w, 100, false)?;
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let done = host.batched(|h| h.transition(1, LIFT, true, m))?;
    let start = Instant::now();
    while !done.finished() && start.elapsed() < Duration::from_secs(3) {
        Input::pump(&mut [])?;
        Input::wait(&host, done.left().min(Duration::from_millis(20)))?;
    }
    assert!(done.finished() && start.elapsed() < Duration::from_millis(1900));
    Ok(())
}
/// PNGs of the banner mid-drop and the Notification Center rows for the owner (hidden).
#[test]
#[ignore = "writes pictures to the C2_SHOTS folder"]
fn c2_shots() -> Result<()> {
    let Ok(dir) = std::env::var("C2_SHOTS") else {
        return Ok(());
    };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let n = &feed::fixtures(1, feed::now())[0];
    for (name, at) in [("banner-drop-mid", 60), ("banner-settled", 700)] {
        let mut host = ui.host(Kind::Bar, &banner_window(&ui, n, false, 0)?, 200, false)?;
        host.clip_root(false)?;
        host.place([0, 0], 22., DROP_ROOM)?;
        let m = o.motion("banner");
        host.arrive(
            1,
            [0., DROP],
            Motion {
                preset: Preset::Bouncy,
                ..m
            },
        )?;
        host.transition(
            1,
            glass_ui::Appear {
                scale: 1.,
                ..glass_ui::Appear::ENTER
            },
            false,
            m,
        )?;
        crate::preview::proof_shot(&host, &dir.join(format!("{name}.png")), at)?;
    }
    // The next banner behind the leaving one, and settled, with one more card behind it.
    let short = sample_card(feed::now());
    for (name, dark) in [("light", false), ("dark", true)] {
        wear(if dark { Tone::Dark } else { Tone::Light });
        let tree = banner_window(&ui, n, false, 2)?;
        let (w, h) = tree.size();
        let under = if dark { 0xff101214 } else { 0xffffffff };
        let scene = rect(w + 40, h + 40, under, 0.)?.with_children(vec![(20, 20, tree)])?;
        picture(&ui, &format!("stack-{name}"), &scene)?;
    }
    for (name, front, card) in [("shrinks", n, &short), ("grows", &short, n)] {
        let old = Banner::new(&ui, front.clone(), &o, 2, None)?.surface;
        let mut next = Banner::new(&ui, card.clone(), &o, 1, Some(&old))?;
        let shot = |b: &Banner, step: &str, at| {
            let file = dir.join(format!("banner-{name}-{step}.png"));
            crate::preview::proof_shot(&b.surface.host, &file, at)
        };
        shot(&next, "1-forward", 60)?;
        shot(&next, "2-there", 300)?;
        next.settle(&ui, &o)?;
        shot(&next, "3-settling", 90)?;
        shot(&next, "4-settled", 600)?;
    }
    for (name, at) in [("nc-rows-rising", 150), ("nc-rows", 900)] {
        let mut c = list::Center::timing_fixture(200);
        c.show(&ui, &o)?;
        let s = c.surface.as_ref().ok_or("surface")?;
        crate::preview::proof_shot(&s.host, &dir.join(format!("{name}.png")), at)?;
    }
    Ok(())
}
#[test]
fn game_keeps_banners_in_the_list() {
    let o = Options::default();
    // A game holds the screen: gaming Focus holds new cards (listed, not shown).
    assert!(o.focus(true) && !o.focus(false));
    // Banners due during the game are dropped, so none burst out after it.
    let mut queue: VecDeque<_> = (feed::fixtures(3, feed::now()).into_iter())
        .map(|c| (c, 0))
        .collect();
    clear_suppressed(&mut queue, true, false);
    assert!(queue.is_empty());
}

#[test]
fn focus_exceptions_and_expiry() {
    let mut o = Options::default();
    let mut card = feed::fixtures(1, feed::now()).remove(0);
    std::sync::Arc::make_mut(&mut card).name = "SLACK".into();
    assert!(o.allowed("work", &card));
    assert!(!o.allowed("sleep", &card));
    o.values.insert("focus_work".into(), String::new());
    assert!(!o.allowed("work", &card));
    std::sync::Arc::make_mut(&mut card).title = "Incoming voice call".into();
    assert!(o.allowed("dnd", &card));
    std::sync::Arc::make_mut(&mut card).title = "Missed call".into();
    assert!(!o.allowed("dnd", &card));
    assert!(o.allowed("dnd", &timer_card(1)));
    o.values.insert("dnd".into(), "1".into());
    o.values.insert(
        "focus_until".into(),
        (control_center::focus::now_ticks() - 1).to_string(),
    );
    assert!(o.chosen(false).is_empty());
}
#[test]
fn paste_and_delete_word_reach_the_text_boxes() {
    let (mut s, mut h) = (String::from("see you "), None);
    let paste = || Some("at\r\nnine\tsharp".to_string());
    type_unit_with(&mut s, &mut h, 22, paste);
    assert_eq!(s, "see you at nine sharp");
    type_unit_with(&mut s, &mut h, 127, || None);
    assert_eq!(s, "see you at nine ");
    type_unit_with(&mut s, &mut h, 127, || None);
    assert_eq!(s, "see you at ");
    type_unit_with(&mut s, &mut h, 22, || Some("é".repeat(2000)));
    assert!(s.len() <= 1024 && s.ends_with('é'));
    type_unit_with(&mut s, &mut h, 22, || None);
}
#[test]
fn the_banner_reaches_the_screen_edge_so_it_can_be_flicked_away() -> Result<()> {
    let ui = Ui::new_proof()?;
    let n = &feed::fixtures(1, feed::now())[0];
    assert_eq!(banner_window(&ui, n, false, 0)?.size().0, WIDTH + 16);
    Ok(())
}
#[test]
fn waiting_banners_stand_behind_the_front_one() -> Result<()> {
    let ui = Ui::new_proof()?;
    let at = feed::now();
    let mut o = Options::default();
    let cards = feed::fixtures(4, at);
    let plain = banner_window(&ui, &cards[0], false, 0)?;
    let h = plain.size().1;
    assert_eq!(plain.rect_of(STACK), None);
    for edges in 1..=2u32 {
        let tree = banner_window(&ui, &cards[0], false, edges as usize)?;
        assert_eq!(tree.size(), (WIDTH + EDGE, h + PEEK * edges));
        assert_eq!(tree.rect_of(1), Some([0, 0, WIDTH, h]), "the card itself");
        assert_eq!(tree.children()[0].key(), Some(STACK), "under the card");
        let up = list::tucked(22);
        let edge = Some([8, h - up, WIDTH - 16, PEEK + up]);
        assert_eq!(tree.rect_of(STACK + 1), edge);
    }
    // Two edges at most; a paused app's cards are not waiting.
    let mut queue: VecDeque<Waiting> = cards.iter().map(|c| (c.clone(), 0)).collect();
    assert_eq!(waiting(&queue, &o, at), 2);
    queue.truncate(1);
    assert_eq!(waiting(&queue, &o, at), 1);
    o.pause(&cards[0].app, Some(60), at, false);
    assert_eq!(waiting(&queue, &o, at), 0);
    // The edges follow the queue, survive the hover and the card's lift, and go with a reply.
    let o = Options::default();
    let mut b = Banner::new(&ui, cards[0].clone(), &o, 0, None)?;
    let stands = |s: &Surface| s.host.layer(STACK).is_ok();
    b.stack(&ui, 2, &o)?;
    assert!(stands(&b.surface));
    b.hover(&ui, true, &o)?;
    assert!(stands(&b.surface) && b.surface.host.layer(STACK + 2).is_ok());
    b.hover(&ui, false, &o)?;
    b.swipe = Some(list::Pull::new());
    b.stack(&ui, 0, &o)?;
    assert_eq!(b.edges, 2, "nothing moves under a finger");
    b.swipe = None;
    b.stack(&ui, 1, &o)?;
    assert!(b.surface.host.layer(STACK + 2).is_err());
    if let Some((old, _)) = b.leave(&o) {
        assert!(stands(&old), "they wait for the next one");
    }
    Ok(())
}
/// The next card stands behind the leaving one from the start, on a plate of the same size (it
/// takes over its glass), and only then takes its own height.
#[test]
fn the_next_banner_comes_forward_while_the_front_one_leaves() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let tall = feed::fixtures(1, feed::now()).remove(0);
    let short = sample_card(feed::now());
    let height = |c: &Card| -> Result<u32> { Ok(banner_tree(&ui, c, false)?.size().1) };
    let (was, own) = (height(&tall)?, height(&short)?);
    assert!(own < was);
    for (front, next, was, own) in [(&tall, &short, was, own), (&short, &tall, own, was)] {
        let b = Banner::new(&ui, front.clone(), &o, 1, None)?;
        let stands = |s: &Surface| s.host.layer(STACK).is_ok();
        assert!(b.height.is_none() && stands(&b.surface));
        let old = b.leave(&o).map(|(old, _)| old).ok_or("it leaves")?;
        let mut n = Banner::new(&ui, next.clone(), &o, 1, Some(&old))?;
        assert_eq!(n.height, Some(was));
        let plate = |n: &Banner| -> Result<u32> {
            let host = &n.surface.host;
            Ok((host.layer(1)?.Size()?.Y / host.scale()).round() as u32)
        };
        assert!(plate(&n)? == was && stands(&n.surface));
        n.settle(&ui, &o)?;
        assert!(plate(&n)? == own && n.height.is_none());
    }
    // The loop starts it at once, not after the way out.
    let source = include_str!("mod.rs").replace("\r\n", "\n");
    assert!(source.contains("&& (fading.is_empty() || behind.is_some())\n"));
    assert!(source.contains("&& !m.instant && !m.fade\n"));
    Ok(())
}
/// The leaving card's words are gone when the next one's come, and its glass is not.
#[test]
fn a_leaving_card_drops_its_words_before_the_next_ones_come() -> Result<()> {
    const { assert!(FORWARD.delay >= WORDS_OUT.ms && LIFT.ms > WORDS_OUT.ms) };
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let card = sample_card(feed::now());
    let b = Banner::new(&ui, card, &o, 1, None)?;
    let mut seen = glass_ui::diagnostics::Observer::proof(&b.surface.host)?;
    // How much the words differ from the plate round them, in each frame of `ms`.
    let mut words = |host: &Host, name: &str, ms: u64| -> Result<Vec<(u128, u64)>> {
        // (`inspect_fixture` drops a frame without anything bright, which is what this looks for.)
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let one = std::env::temp_dir().join("glass-leaving-card.png");
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(2))?;
            let at = start.elapsed().as_millis();
            let own = |d: &std::path::PathBuf| d.join(format!("{name}-{at:04}.png"));
            let file = dir.as_ref().map_or_else(|| one.clone(), own);
            seen.inspect_bar(&file, |w, h, px| {
                let steps = |row: &[u8]| -> u64 {
                    let px = row.as_chunks::<4>().0;
                    let pairs = px.iter().zip(px.iter().skip(1));
                    pairs.map(|(a, b)| u64::from(a[1].abs_diff(b[1]))).sum()
                };
                let row = w as usize * 4;
                let rows = px.chunks_exact(row).take(h as usize - 40).skip(60);
                out.push((at, rows.map(|r| steps(&r[80..row * 3 / 4])).sum()));
            })?;
        }
        let _ = std::fs::remove_file(one);
        Ok(out)
    };
    let full = words(&b.surface.host, "leave-rest", 700)?;
    let full = full.last().ok_or("no frame")?.1;
    let (old, _) = b.leave(&o).ok_or("it leaves")?;
    let frames = words(&old.host, "leave", 240)?;
    // A frame is read up to some 60 ms after its commit; the lift would take 250 ms.
    let late: Vec<_> = frames.iter().filter(|f| f.0 >= 180).collect();
    assert!(
        full > 1000 && late.iter().all(|f| f.1 * 10 < full) && !late.is_empty(),
        "{full}: {frames:?}"
    );
    Ok(())
}
/// B19: a message with a code or a time lands on its app's banner. The card grows, and its new
/// chip shows only once there is room for it: at once, it stood cut in half at the edge that
/// travels, and looked like a chip under the card (pictures: `GLASS_PICTURES=<dir>`).
#[test]
fn a_growing_banner_makes_room_before_its_chip_shows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    // (With Windows' own animations off, nothing would travel here.)
    o.values.insert("anim_follow_windows".into(), "0".into());
    let note = |id: u32, body: &str| {
        let mut n = sample_card(feed::now());
        let c = std::sync::Arc::make_mut(&mut n);
        c.id.0 = id;
        (c.app, c.title, c.body) = ("acme".into(), "Acme".into(), body.into());
        n
    };
    let mut banner = Some(Banner::new(
        &ui,
        note(1, "482913 is your code"),
        &o,
        0,
        None,
    )?);
    let mut eye =
        glass_ui::diagnostics::Observer::proof(&banner.as_ref().ok_or("no banner")?.surface.host)?;
    let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
    // Each frame of `ms`: the card's bottom edge, and the lowest row with anything of the chip.
    // Last: how much the chip's fill stands out from the bare card beside it, in its top rows.
    let mut watch = |b: &Banner, name: &str, ms: u64| -> Result<Vec<(u128, usize, usize, u32)>> {
        let (mut seen, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(&b.surface.host, Duration::from_millis(2))?;
            let at = start.elapsed().as_millis();
            let file = dir.as_ref().map(|d| d.join(format!("{name}-{at:04}.png")));
            eye.inspect_fading(file.as_deref(), |w, _, px| {
                let low = |from: usize, to: usize| {
                    px.chunks_exact(w as usize * 4)
                        .rposition(|row| {
                            row[from * 4..to * 4]
                                .iter()
                                .skip(3)
                                .step_by(4)
                                .any(|a| *a > 24)
                        })
                        .unwrap_or(0)
                };
                let one = |x: usize| &px[(182 * w as usize + x) * 4..][..4];
                let shown = (one(80).iter().zip(one(500)))
                    .map(|(a, b)| u32::from(a.abs_diff(*b)))
                    .sum();
                seen.push((at, low(500, 600), low(60, 260), shown));
            })?;
        }
        Ok(seen)
    };
    watch(banner.as_ref().ok_or("no banner")?, "rest", 900)?;
    // Twice: a card that has already sprung once must not begin at its end size.
    for (id, body) in [
        (2, "Hello there"),
        (3, "482913 is your code"),
        (4, "Hello there"),
        (5, "593024 is your code"),
        (6, "Hello there"),
        (7, "Shall we meet tomorrow at 18:00?"),
    ] {
        deliver(
            &ui,
            &o,
            &mut banner,
            &mut VecDeque::new(),
            note(id, body),
            &HashSet::new(),
        )?;
        let b = banner.as_ref().ok_or("no banner")?;
        let host = &b.surface.host;
        assert!(host.layer(1)?.Clip().is_ok() && host.layer(10)?.Clip().is_ok());
        let (code, when) = (code_chip::CODE + 10, when_chip::WHEN + 10);
        assert_eq!(host.layer(code).is_ok(), body.contains("code"));
        assert_eq!(host.layer(when).is_ok(), body.contains("18:00"));
        let chip = host.layer(code).is_ok() || host.layer(when).is_ok();
        let seen = watch(b, &format!("grow{id}"), 700)?;
        let (small, full) = (191, 259);
        let on_the_way = |f: &&(u128, usize, usize, u32)| (small + 5..full - 5).contains(&f.1);
        assert!(seen.iter().any(|f| on_the_way(&f)), "it jumped: {seen:?}");
        let end = seen.last().ok_or("no frame")?.1;
        assert!(
            end.abs_diff(if chip { full } else { small }) < 3,
            "{seen:?}"
        );
        assert!(seen.iter().all(|f| f.2 <= f.1), "{seen:?}");
        if chip {
            // The chip's own bottom row is 231.
            let (lit, room) = (seen.last().ok_or("no frame")?.3, full - 30);
            assert!(lit > 40, "no chip at the end: {seen:?}");
            let early = |f: &(u128, usize, usize, u32)| (small + 5..room).contains(&f.1);
            assert!(seen.iter().any(early), "no frame of a short card: {seen:?}");
            assert!(
                seen.iter().all(|f| f.3 * 4 <= lit || f.1 >= room),
                "cut chip: {seen:?}"
            );
        }
    }
    Ok(())
}
#[test]
fn a_call_stays_a_minute_with_its_buttons() -> Result<()> {
    let ui = Ui::new_proof()?;
    let plain = feed::fixtures(1, feed::now()).remove(0);
    let mut call = plain.clone();
    std::sync::Arc::make_mut(&mut call).title = "Incoming call".into();
    let o = Options::default();
    assert_eq!(lasts(&o, &plain), Duration::from_secs(6));
    assert_eq!(lasts(&o, &call), Duration::from_secs(60));
    let h = |c: &Card| -> Result<u32> { Ok(banner_tree(&ui, c, false)?.size().1) };
    assert_eq!(h(&call)?, h(&plain)? + 34);
    Ok(())
}
#[test]
fn a_long_message_stays_a_short_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut n = feed::fixtures(2, feed::now()).remove(1);
    let short = banner_tree(&ui, &n, false)?.size().1;
    let note = std::sync::Arc::make_mut(&mut n);
    note.title = "A very long subject line ".repeat(8);
    note.body = "Long message\n".repeat(60);
    let banner = banner_tree(&ui, &n, false)?.size().1;
    assert!(banner <= short + 40, "{short} {banner}");
    let row = message(&ui, &n, 348, 100, false, false)?.size().1;
    assert!(row > banner && row < 220, "{banner} {row}");
    Ok(())
}
#[test]
fn a_burst_from_one_app_keeps_one_banner() {
    let cards = feed::fixtures(2, feed::now());
    let mut next = cards[1].clone();
    std::sync::Arc::make_mut(&mut next).app = cards[0].app.clone();
    assert!(merges(&cards[0], false, &next));
    assert!(!merges(&cards[0], true, &next), "never over a reply");
    assert!(!merges(&cards[0], false, &cards[1]), "another app");
    let mut call = cards[0].clone();
    std::sync::Arc::make_mut(&mut call).title = "Incoming call".into();
    assert!(!merges(&call, false, &next), "never over a call");
    assert!(
        !merges(&timer_card(0), false, &timer_card(1)),
        "Glass's own"
    );
}
/// Four toasts of one app, however they fall into the reads of Windows' list.
#[test]
fn a_burst_ends_on_its_newest_message_and_counts_them_all() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let at = feed::now();
    let note = |i: u32| {
        Card::new(feed::Note {
            id: Id(i, at + i64::from(i)),
            name: "Sender".into(),
            title: format!("message {i}"),
            ..(*feed::fixtures(2, at)[1]).clone()
        })
    };
    for reads in [
        &[&[1][..], &[2], &[3], &[4]][..],
        &[&[2, 1], &[4, 3]],
        &[&[1], &[2], &[4, 3]],
        &[&[4, 3, 2, 1]],
    ] {
        let (mut banner, mut queue): (Option<Banner>, _) = (None, VecDeque::new());
        for read in reads {
            for card in in_order(read.iter().map(|&i| note(i)).collect()) {
                deliver(&ui, &o, &mut banner, &mut queue, card, &HashSet::new())?;
            }
            if let (None, Some((card, updates))) = (&banner, queue.pop_front()) {
                let mut b = Banner::new(&ui, card, &o, 0, None)?;
                b.updates = updates;
                banner = Some(b);
            }
        }
        let b = banner.ok_or("a banner")?;
        assert_eq!(b.card.title, "message 4", "{reads:?}");
        assert_eq!(b.card.name, "Sender · 4 updates", "{reads:?}");
        assert!(queue.is_empty());
    }
    Ok(())
}
#[test]
fn remind_me_is_kept_fires_once_and_expires() {
    let now = feed::now();
    let cards = feed::fixtures(2, now);
    let mut o = Options::default();
    o.remind(cards[0].id, Some(now + 100), now, false);
    assert!(o.later() == vec![(cards[0].id, now + 100)]);
    assert!(o.take_due(&cards, &[], now, true, true).is_empty());
    let due = o.take_due(&cards, &[], now + 100, true, true);
    assert_eq!(due.len(), 1);
    assert!(due[0].id == cards[0].id);
    o.shown(cards[0].id, now + 100, false);
    assert!(
        o.take_due(&cards, &[], now + 200, true, true).is_empty(),
        "once"
    );
    assert!(o.later() == vec![(cards[0].id, -(now + 100))]);
    let day = 86_400 * feed::SECOND;
    o.remind(cards[1].id, Some(now + 2 * day), now + 2 * day - 1, false);
    assert_eq!(o.later().len(), 1, "a day after it was due it is gone");
    o.remind(cards[1].id, None, now, false);
    assert!(o.later().is_empty());
}
#[test]
fn a_reply_field_shows_without_hover() -> Result<()> {
    let ui = Ui::new_proof()?;
    let with = feed::fixtures(1, feed::now()).remove(0);
    let mut without = with.clone();
    std::sync::Arc::make_mut(&mut without).buttons.clear();
    let h = |c: &Card| -> Result<u32> { Ok(banner_tree(&ui, c, false)?.size().1) };
    assert_eq!(h(&with)?, h(&without)? + 40);
    Ok(())
}
#[test]
fn a_reminder_waits_until_a_banner_can_show() {
    let cards = feed::fixtures(1, feed::now());
    let mut o = Options::default();
    let now = feed::now();
    o.remind(cards[0].id, Some(now), now - 1, false);
    assert!(o.take_due(&cards, &[], now, true, false).is_empty());
    assert_eq!(
        o.take_due(&cards, &[], now, true, true).len(),
        1,
        "still pending"
    );
    // Taken for a banner that never came up (a game began, a paused app): still pending.
    assert_eq!(o.take_due(&cards, &[], now, true, true).len(), 1);
}
#[test]
fn no_screenshot_tool_look_is_due_in_a_game() {
    let capture = Capture::default();
    for off in [false, true] {
        assert!(!capture_wait(&capture, true, off).is_zero());
    }
    assert_eq!(capture_wait(&capture, false, true), Duration::from_secs(5));
    assert_eq!(capture_wait(&capture, false, false), Duration::ZERO);
}
#[test]
fn a_banner_keeps_its_call() {
    let cards = feed::fixtures(1, feed::now());
    let next = Card::new(feed::Note {
        id: Id(cards[0].id.0.wrapping_add(1), cards[0].id.1),
        ..(*cards[0]).clone()
    });
    let same = cards[0].clone();
    assert!(
        replaces(&cards[0], false, false, &same, true),
        "its own update"
    );
    // Previews off: the title no longer says it is a call, the banner still does.
    assert!(!replaces(&cards[0], false, true, &next, false));
    assert!(!replaces(&cards[0], false, false, &next, true));
}

#[test]
fn a_banner_sits_beside_an_open_bar_panel() {
    // Nothing open, or a panel that is nowhere near: the usual corner.
    assert_eq!(clear_of(1500, 420, &[]), 1500);
    assert_eq!(clear_of(1500, 420, &[(0, 380)]), 1500);
    // Under the banner: left of the panel.
    assert_eq!(clear_of(1500, 420, &[(1530, 1906)]), 1110);
    // No room beside it: the usual corner rather than off the screen.
    assert_eq!(clear_of(100, 420, &[(120, 500)]), 100);
}
