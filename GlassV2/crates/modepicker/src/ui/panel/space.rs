//! Cleanup's second tab, "Where it went": one block per big folder on C:, the bigger the more
//! space, and the same list under them. Only shows: nothing here deletes.
use super::*;
use glass_sys::space::{Block, Folder, Map, treemap};

pub(in crate::ui) const TABS: [(View, &str, ()); 2] = [
    (View::Cleanup, "Clear", ()),
    (View::Space, "Where it went", ()),
];
const H: u32 = 190;
const GAPS: u32 = 2;
/// The picture's keys and the rows' behind them. Neighbouring levels (one folder in, one up)
/// take turns, so a block never turns into another folder's.
const KEYS: usize = 200;
const BLOCKS: usize = 10;
const ROWS: usize = 70;
const LEVEL: usize = 300;
const LOOK_H: u32 = 62;

const COLOURS: [u32; 8] = [
    0xff82baff, 0xffbb91ff, 0xffffad67, 0xff64e5be, 0xffffce64, 0xffff9bb3, 0xff7fd4f5, 0xffa9d86e,
];

/// How much of `of` bytes has been looked at (0: nothing known).
pub(in crate::ui) fn share(bytes: u64, of: u64) -> f32 {
    (bytes as f64 / of.max(1) as f64).min(1.) as f32 * f32::from(of > 0)
}
/// "Looking… 34.0 GB of about 375.0 GB", one fixed width: a new number repaints only its sprite.
pub(in crate::ui) fn looking_label(
    ui: &Ui,
    t: Theme,
    bytes: u64,
    of: u64,
) -> Result<glass_ui::Node> {
    let w = INNER - 64;
    let text = match of {
        0 => format!("Looking… {} so far", size(bytes)),
        _ => format!("Looking… {} of about {}", size(bytes), size(of)),
    };
    Ok(ui
        .label(&text, ROW_TITLE.0, ROW_TITLE.1, w, false, t.text)?
        .fixed_width(w, glass_ui::Align::Start)?)
}
/// The line under the map: the pointed block's name and size, else how to get one. One fixed
/// size, so only its sprite changes.
pub(in crate::ui) fn block_label(ui: &Ui, t: Theme, said: Option<&str>) -> Result<glass_ui::Node> {
    let text = said.unwrap_or("Point at a block to see its name");
    Ok(ui
        .label(text, TILE_SUB.0, TILE_SUB.1, INNER, false, t.muted)?
        .fixed_width(INNER, glass_ui::Align::Start)?)
}
/// `name` in at most `rows` lines of a block, `w` wide: broken between words, and what still does
/// not fit ends in "…". Empty when not even a few letters fit.
fn wrapped(c: &Canvas, name: &str, w: u32, rows: usize, font: Font) -> Result<Vec<String>> {
    let mut lines = vec![String::new()];
    for word in name.split_whitespace() {
        let line = &lines[lines.len() - 1];
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if line.is_empty() || lines.len() >= rows || c.measure(&joined, font)?.0 <= w {
            lines.pop();
            lines.push(joined);
        } else {
            lines.push(word.to_owned());
        }
    }
    for line in &mut lines {
        // (No line holds more letters than this.)
        let mut n = line.chars().count().min(w as usize / 2);
        let mut cut = fit(line, n.max(1));
        while n > 4 && c.measure(&cut, font)?.0 > w {
            n -= 1;
            cut = fit(line, n);
        }
        if c.measure(&cut, font)?.0 > w {
            return Ok(Vec::new());
        }
        *line = cut;
    }
    Ok(lines)
}
fn name(map: &Map, block: Block) -> String {
    match block {
        Block::Folder(i) => map.name(i),
        b => b.label().unwrap_or_default().into(),
    }
}

/// The blocks, or how far the look is; returns where the rows start.
pub(super) fn picture(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let t = c.t;
    let map = &m.more.v2.space;
    let level = KEYS + LEVEL * (map.depth() % 2);
    c.section(level);
    let mut end = y;
    if let Some((_, bytes)) = map.looking {
        c.rect(PAD, y, INNER, LOOK_H, t.card, 14.)?;
        c.glyph([PAD + 16, y, 20, LOOK_H], '\u{e721}', 15., t.text)?;
        let of = m.more.v2.space_of;
        let label = looking_label(c.ui, t, bytes, of)?;
        let key = c.key();
        c.put(key, PAD + 48, y + 14, label);
        let track = [PAD + 48, y + 42, INNER - 64, 5];
        let bar = c.bar(track, t.card_on, t.accent, share(bytes, of))?;
        c.marks.space = Some([key, bar]);
        end += LOOK_H + GAP;
    } else {
        let blocks = map.blocks();
        let sizes: Vec<u64> = blocks.iter().map(|b| b.1).collect();
        let first = c.last_key() + BLOCKS;
        // Some block could not say its whole name.
        let mut short = false;
        // Each is drawn GAPS smaller, so the last ones end on the page's edge.
        let areas = treemap(&sizes, [PAD, y, INNER + GAPS, H + GAPS]);
        for (i, ((block, bytes), [x, y, w, h])) in blocks.iter().zip(areas).enumerate() {
            let (w, h) = (w.saturating_sub(GAPS), h.saturating_sub(GAPS));
            if w == 0 || h == 0 {
                continue;
            }
            let id = first + 5 * i;
            let fill = match block {
                Block::Folder(n) => {
                    let tint = t.hue(COLOURS[n % COLOURS.len()]);
                    let (off, on) = if t.light { (0x48, 0x70) } else { (0x3c, 0x60) };
                    c.hover_fill(id, id + 1, alpha(tint, off), alpha(tint, on))
                }
                _ => t.card,
            };
            c.rect_keyed(
                id + 1,
                [x, y, w, h],
                fill,
                (w.min(h) as f32 / 2.).min(8.),
                None,
            )?;
            let name = match block {
                // Its full words stand in the list.
                Block::Rest => "Everything else".into(),
                _ => name(map, *block),
            };
            let amount = size(*bytes);
            // The name first, on two lines if it must; a low block has it in its middle. The size
            // only where it fits whole under it; the list below has them all.
            let font = if h >= c.measure(&name, KEY)?.1 {
                KEY
            } else {
                TAG
            };
            let th = c.measure(&name, font)?.1;
            let (mut at, rows) = if h >= th + 10 {
                (y + 6, ((h - 10) / th).min(2) as usize)
            } else {
                (y + h.saturating_sub(th) / 2, usize::from(h >= th))
            };
            let lines = if rows > 0 && w > 14 {
                wrapped(c, &name, w - 14, rows, font)?
            } else {
                Vec::new()
            };
            for (j, line) in lines.iter().enumerate() {
                let tw = c.measure(line, font)?.0;
                let label = c.label(line, font, tw, t.text)?;
                c.put(id + 2 + j, x + 7, at, label);
                at += th;
            }
            short |= lines.join(" ") != name;
            let (tw, th) = c.measure(&amount, TILE_SUB)?;
            if tw + 14 <= w && at + th + 4 <= y + h {
                let label = c.label(&amount, TILE_SUB, tw, t.text)?;
                c.put(id + 4, x + 7, at, label);
            }
            let said = format!("{}, {amount}", self::name(map, *block));
            let act = match block {
                Block::Folder(n) => Act::SpaceInto(*n),
                _ => Act::SpaceName,
            };
            c.hit(id, [x, y, w, h], act, &said, Role::Button)?;
            c.marks.blocks.push((id, said));
        }
        if !blocks.is_empty() {
            end += H + GAP;
        }
        if short {
            let label = block_label(c.ui, t, c.marks.block(c.hover))?;
            let key = first - 1;
            let tall = label.size().1;
            c.put(key, PAD, y + H + 6, label);
            c.marks.block_line = Some(key);
            end += tall;
        }
    }
    c.section(level + ROWS);
    Ok(end)
}

pub(in crate::ui) fn page(m: &Model) -> Page {
    let map = &m.more.v2.space;
    let mut rows = Vec::new();
    if map.inside() {
        rows.push(row('\u{e74a}', "Up", "Back to the folder above").act(Act::SpaceUp));
    }
    rows.push(row('\u{e838}', "Open this folder", "Shows it in Explorer").act(Act::SpaceOpen));
    let known = map.here().is_some_and(|h| !h.closed);
    if map.looking.is_none() && !known {
        rows.push(
            row('\u{e72c}', "Look again", "The last look was stopped").act(Act::Open(View::Space)),
        );
    } else if map.looking.is_none() {
        let blocks = map.blocks();
        if blocks.is_empty() {
            rows.push(row('\u{e946}', "Nothing in here", ""));
        }
        for (block, bytes) in blocks {
            let about = format!("About {}", size(bytes));
            let mut r = row('\u{e8b7}', name(map, block), about);
            match block {
                Block::Folder(i) => (r.act, r.go) = (Some(Act::SpaceInto(i)), true),
                _ => r.glyph = Some('\u{e8a5}'),
            }
            rows.push(r);
        }
    }
    let foot = "Only shows. Nothing here deletes.";
    simple("WHERE THE SPACE WENT", &map.title(), rows, foot)
}

/// Made-up folders for preview mode and the tests: those never look at the disk.
pub(in crate::ui) fn sample() -> Folder {
    const GB: u64 = 1 << 30;
    let folder = |name: &str, files: u64, kids: Vec<Folder>| Folder {
        name: name.into(),
        size: files + kids.iter().map(|k| k.size).sum::<u64>(),
        kids,
        files,
        ..Folder::default()
    };
    let games = vec![
        folder("Racing", 62 * GB, vec![]),
        folder("Football", 41 * GB, vec![]),
        folder("Puzzles", 3 * GB, vec![]),
    ];
    let me = vec![
        folder("Videos", 38 * GB, vec![]),
        folder("Downloads", 17 * GB, vec![]),
        folder("Pictures", 9 * GB, vec![]),
    ];
    folder(
        "",
        GB / 5,
        vec![
            folder("Games", GB, games),
            folder("Users", 0, vec![folder("Sam", GB / 2, me)]),
            folder("Program Files", 24 * GB, vec![]),
            folder("ProgramData", 8 * GB, vec![]),
            folder("Program Files (x86)", 6 * GB, vec![]),
            folder("Drivers", GB / 3, vec![]),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    use glass_sys::space::Said;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    fn seen(looking: bool) -> Model {
        let mut m = model(true);
        m.view = View::Space;
        let map = &mut m.more.v2.space;
        map.looking = Some((7, 34 << 30));
        if !looking {
            assert!(map.hear(7, Said::Done(sample())));
            map.set_used(250 << 30);
        }
        m
    }
    fn into(f: &Frame) -> Vec<(usize, &Hit)> {
        (f.hits.iter())
            .filter_map(|h| match h.act {
                Act::SpaceInto(i) => Some((i, h)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_folder_is_a_block_and_a_row_and_the_biggest_is_first() -> R {
        let ui = Ui::new_proof()?;
        for light in [false, true] {
            let f = render(&ui, Theme::new(light), &seen(false), None, 0)?;
            assert!(f.cut.is_empty() && f.outside.is_empty(), "{:?}", f.cut);
            let hits = into(&f);
            assert_eq!(hits.len(), 12, "six folders, twice");
            let area = |n: usize| hits[n].1.r[2] * hits[n].1.r[3];
            assert!(area(0) > area(2) && area(2) > area(5));
            assert!(f.find(&Act::SpaceUp).is_none(), "nothing above C:");
            assert!(f.find(&Act::SpaceOpen).is_some());
        }
        // Inside: its own keys, so nothing turns into another folder's block.
        let mut m = seen(false);
        let top = render(&ui, Theme::new(false), &m, None, 0)?;
        assert!(m.more.v2.space.enter(0).is_none(), "already known");
        let inside = render(&ui, Theme::new(false), &m, None, 0)?;
        assert!(inside.find(&Act::SpaceUp).is_some());
        let ids = |f: &Frame| into(f).iter().map(|h| h.1.id).collect::<Vec<_>>();
        assert!(ids(&inside).iter().all(|id| !ids(&top).contains(id)));
        Ok(())
    }

    /// Live, "Program Files (x86)" was only a size and the flat ProgramData block had nothing.
    #[test]
    fn narrow_and_flat_blocks_still_say_their_name() -> R {
        const GB: u64 = 1 << 30;
        let ui = Ui::new_proof()?;
        let mut m = seen(true);
        let folder = |(name, tenths): (&str, u64)| Folder {
            name: name.into(),
            size: tenths * GB / 10,
            ..Folder::default()
        };
        let kids = [
            ("Users", 1818),
            ("Program Files", 617),
            ("Program Files (x86)", 325),
            ("ProgramData", 101),
        ];
        let top = Folder {
            size: 3765 * GB / 10,
            files: 904 * GB / 10,
            kids: kids.map(folder).into(),
            ..Folder::default()
        };
        let used = top.size;
        assert!(m.more.v2.space.hear(7, Said::Done(top)));
        m.more.v2.space.set_used(used);
        for light in [false, true] {
            let f = render(&ui, Theme::new(light), &m, None, 0)?;
            assert!(f.cut.is_empty() && f.outside.is_empty(), "{:?}", f.cut);
            for (i, hit) in into(&f).iter().take(4) {
                let block = hit.r;
                let first = f.tree.rect_of(hit.id + 2);
                let [x, y, w, h] = first.ok_or(format!("{i} has no name in {block:?}"))?;
                assert!(x >= block[0] && x + w <= block[0] + block[2]);
                assert!(y >= block[1] && y + h <= block[1] + block[3], "{i}");
            }
        }
        // The sample's blocks are flatter still (13 DIP).
        let f = render(&ui, Theme::new(false), &seen(false), None, 0)?;
        for (i, hit) in into(&f).iter().take(5) {
            assert!(f.tree.rect_of(hit.id + 2).is_some(), "{i}: {:?}", hit.r);
        }
        // Between words first; then a cut; and nothing where only a letter would stand.
        let c = Canvas::new(&ui, Theme::new(false), None, 0);
        let lines = |w, rows| wrapped(&c, "Program Files (x86)", w, rows, KEY);
        assert_eq!(lines(80, 2)?, ["Program Files", "(x86)"]);
        assert_eq!(lines(300, 2)?, ["Program Files (x86)"]);
        assert!(lines(80, 1)?[0].ends_with('…'));
        assert!(lines(8, 1)?.is_empty());
        Ok(())
    }

    /// Live, very small blocks had no name at all: the line under the map says it.
    #[test]
    fn a_small_block_says_its_name_in_the_line_below() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let m = seen(false);
        let f = render(&ui, t, &m, None, 0)?;
        let key = f.marks.block_line.ok_or("a line")?;
        let line = f.tree.rect_of(key).ok_or("no line")?;
        // Every block that is drawn says a name, folder or not, also one without a word on it.
        assert_eq!(f.marks.blocks.len(), m.more.v2.space.blocks().len());
        let mut bare = 0;
        for (id, said) in &f.marks.blocks {
            let r = f.hits.iter().find(|h| h.id == *id).ok_or("no target")?.r;
            assert!(r[1] + r[3] <= line[1], "{said}: the line is below the map");
            assert!(said.contains(", ") && !said.starts_with(','), "{said}");
            bare += usize::from(f.tree.rect_of(id + 2).is_none());
        }
        assert!(bare > 0, "the sample has a block too small for words");
        let words = |k: Option<usize>| -> Result<u32> {
            Ok(block_label(&ui, t, f.marks.block(k))?.size().1)
        };
        let (id, said) = f.marks.blocks.last().ok_or("blocks")?;
        assert_eq!(f.marks.block(Some(*id)), Some(said.as_str()));
        assert_eq!(words(None)?, words(Some(*id))?, "nothing moves");
        // Pointing swaps that one sprite; a redraw while it is pointed at keeps the words.
        assert!(f.fill_only(None, Some(*id)), "no re-render");
        let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 100, false)?;
        let motion = glass_ui::Motion::resolve(
            glass_ui::Preset::Default,
            "menus",
            |_| None,
            true,
            false,
            false,
        );
        let look = |host: &glass_ui::Host| -> Result<Vec<u8>> {
            use std::time::{Duration, Instant};
            let (s, mut obs) = (host.scale(), glass_ui::diagnostics::Observer::proof(host)?);
            let (mut seen, end) = (Vec::new(), Instant::now() + Duration::from_millis(400));
            let [x, y, w, h] = line.map(|v| (v as f32 * s) as usize);
            while Instant::now() < end {
                glass_ui::Input::pump(&mut [])?;
                glass_ui::Input::wait(host, Duration::from_millis(8))?;
                obs.inspect_fixture(None, |full, _, px| {
                    let row = |r: usize| (r * full as usize + x) * 4;
                    let rows = (y..y + h).flat_map(|r| px[row(r)..row(r) + w * 4].iter());
                    seen = rows.copied().collect();
                })?;
            }
            Ok(seen)
        };
        let rest = look(&host)?;
        crate::ui::app::plan_hover(&ui, t, &mut host, &f, None, Some(*id), motion);
        let named = look(&host)?;
        assert!(!rest.is_empty() && named != rest, "the line changed");
        let hovered = render(&ui, t, &m, Some(*id), 0)?;
        assert_eq!(hovered.card, f.card);
        host.set_tree(hovered.tree)?;
        assert!(look(&host)? == named, "a redraw while pointed at keeps it");
        // Where every name fits there is no line.
        let mut m = seen(true);
        let one = Folder {
            size: 1 << 30,
            files: 1 << 30,
            ..Folder::default()
        };
        assert!(m.more.v2.space.hear(7, Said::Done(one)));
        let used = m.more.v2.space.blocks().len();
        let f = render(&ui, t, &m, None, 0)?;
        assert!(used > 2 || f.marks.block_line.is_none());
        Ok(())
    }

    #[test]
    fn a_running_look_changes_one_label_only() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let f = render(&ui, t, &seen(true), None, 0)?;
        assert!(into(&f).is_empty(), "nothing to tap that would move away");
        let [key, bar] = f.marks.space.ok_or("label")?;
        let host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
        let mut host = host;
        host.replace(key, looking_label(&ui, t, 111 << 30, 375 << 30)?)?;
        host.fill_track(bar, share(111 << 30, 375 << 30))?;
        assert_eq!(
            looking_label(&ui, t, 0, 0)?.size(),
            looking_label(&ui, t, 999 << 30, 999 << 30)?.size()
        );
        assert!((share(150, 300) - 0.5).abs() < 1e-6);
        assert_eq!((share(9, 0), share(9, 3)), (0., 1.), "unknown, and past it");
        Ok(())
    }

    #[test]
    fn a_stopped_look_offers_another_and_the_switch_takes_the_tab_away() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let mut m = seen(true);
        m.more.v2.space.stopped();
        let again = |m: &Model| {
            let rows = page(m).rows;
            rows.iter().any(|r| r.title == "Look again")
        };
        assert!(again(&m) && !again(&seen(true)) && !again(&seen(false)));
        m.view = View::Cleanup;
        let tab = |m: &Model| -> Result<bool> {
            let f = render(&ui, t, m, None, 0)?;
            Ok(f.find(&Act::Open(View::Space)).is_some())
        };
        assert!(tab(&m)?);
        let off = "feature_spacemap".to_owned();
        m.more.settings.values.insert(off, "0".into());
        assert!(!tab(&m)?);
        Ok(())
    }
}
