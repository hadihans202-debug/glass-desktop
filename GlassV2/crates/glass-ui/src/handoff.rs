//! How one page hands over to the next, decided from the two trees alone: what is
//! about to be read waits until what was there has faded or moved out of the way.
use crate::{Appear, Node, POSITION, Paint};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Handoff {
    /// ms an arriving layer's entrance waits.
    pub(crate) hold: HashMap<usize, f32>,
    /// Kept layers that were scrolled out of sight: they arrive in place.
    pub(crate) enter: HashSet<usize>,
    /// Kept layers on their way out of sight: they fade, then move unseen.
    pub(crate) leave: HashSet<usize>,
    /// Departing layers that something arrives over.
    pub(crate) crowded: HashSet<usize>,
}

/// [left, top, right, bottom] in DIP, where the scroll position shows it.
type Area = [i32; 4];
fn overlap(a: Area, b: Area) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
struct Place<'a> {
    node: &'a Node,
    parent: Option<usize>,
    area: Area,
    /// Inside every scrolling viewport above it.
    seen: bool,
}
fn places<'a>(
    n: &'a Node,
    parent: Option<usize>,
    origin: [i32; 2],
    clip: Option<Area>,
    scrolled: &dyn Fn(usize) -> f32,
    count: &mut usize,
    out: &mut HashMap<usize, Place<'a>>,
) {
    let id = n.id(*count);
    *count += 1;
    let [x, y] = [origin[0] + n.x as i32, origin[1] + n.y as i32];
    let area = [x, y, x + n.width as i32, y + n.height as i32];
    let seen = clip.is_none_or(|c| overlap(c, area));
    out.insert(
        id,
        Place {
            node: n,
            parent,
            area,
            seen,
        },
    );
    // `Node::viewport`: an empty frame around one taller child.
    let viewport =
        matches!(n.paint, Paint::Empty) && matches!(&n.children[..], [c] if c.height > n.height);
    let clip = if viewport {
        Some(clip.map_or(area, |c| {
            [
                c[0].max(x),
                c[1].max(y),
                c[2].min(area[2]),
                c[3].min(area[3]),
            ]
        }))
    } else {
        clip
    };
    for child in &n.children {
        // A page that got shorter lands on its new end (`Scroll::resize`).
        let up = if viewport {
            scrolled(child.id(*count)).min((child.height - n.height) as f32)
        } else {
            0.
        };
        let origin = [x, y - up.round() as i32];
        places(child, Some(id), origin, clip, scrolled, count, out);
    }
}
/// Share of an exit after which the old content is below reading level.
const GONE: f32 = 0.75;
/// `travel` is how long a sliding layer takes to get out of the way (ms); 0 when
/// nothing may move. `scrolled` is how far a viewport's content is scrolled (DIP).
/// `unseen`: the layer already rests at opacity 0, so nothing waits for it.
pub(crate) fn plan(
    old: &Node,
    new: &Node,
    travel: f32,
    scrolled: &dyn Fn(usize) -> f32,
    unseen: &dyn Fn(usize) -> bool,
) -> Handoff {
    let (mut was, mut is) = (HashMap::new(), HashMap::new());
    places(old, None, [0, 0], None, scrolled, &mut 0, &mut was);
    places(new, None, [0, 0], None, scrolled, &mut 0, &mut is);
    let mut out = Handoff::default();
    // What is still in the way, and for how long.
    let mut going: Vec<(usize, bool, Area, f32)> = Vec::new();
    let mut arriving: Vec<(usize, Area)> = Vec::new();
    // How the kept layers that stay in sight move, by their parent.
    let step = |a: &Place, b: &Place| {
        let [x, y] = [
            b.node.x as i32 - a.node.x as i32,
            b.node.y as i32 - a.node.y as i32,
        ];
        (a.parent, x, y)
    };
    let slides: HashSet<_> = (was.iter())
        .filter_map(|(id, a)| Some((a, is.get(id)?)))
        .filter(|(a, b)| a.seen && b.seen)
        .map(|(a, b)| step(a, b))
        .collect();
    for (&id, a) in was.iter().filter(|(id, _)| **id < POSITION) {
        let Some(b) = is.get(&id) else {
            let mut ms = a.node.exit.map_or(Appear::EXIT.ms, |e| e.ms);
            // Reduce motion (nothing travels): every exit is the 150 ms crossfade.
            if travel <= 0. && ms > 0. {
                ms = 150.;
            }
            if a.parent.is_some_and(|p| is.contains_key(&p)) && ms > 0. && !unseen(id) {
                going.push((id, true, a.area, ms * GONE));
            }
            continue;
        };
        let moved = a.node.x.abs_diff(b.node.x).max(a.node.y.abs_diff(b.node.y)) > 4;
        if travel <= 0. || !moved || a.node.size() != b.node.size() {
            continue;
        }
        // Past the edge in step with one that stays in sight: it slides along, and the viewport
        // cuts it. Fading it instead leaves an empty place beside the ones still sliding.
        let along = slides.contains(&step(a, b));
        match (a.seen, b.seen || (a.seen && along)) {
            (false, true) if along => {}
            (true, true) => going.push((id, false, a.area, travel)),
            (true, false) => {
                out.leave.insert(id);
                going.push((id, false, a.area, Appear::EXIT.ms * GONE));
            }
            (false, true) => {
                out.enter.insert(id);
                arriving.push((id, b.area));
            }
            (false, false) => {}
        }
    }
    arriving.extend(is.iter().filter_map(|(&id, b)| {
        (id < POSITION && !was.contains_key(&id) && b.parent.is_some_and(|p| was.contains_key(&p)))
            .then_some((id, b.area))
    }));
    for (id, area) in arriving {
        // A card that slides with its new row inside is not in that row's way.
        let above: Vec<usize> =
            std::iter::successors(Some(id), |k| is.get(k).and_then(|n| n.parent)).collect();
        for &(other, departing, was_at, ms) in &going {
            if overlap(area, was_at) && !above.contains(&other) {
                let hold = out.hold.entry(id).or_insert(0.);
                *hold = hold.max(ms);
                if departing {
                    out.crowded.insert(other);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Result;
    fn plan(old: &Node, new: &Node, travel: f32) -> Handoff {
        super::plan(old, new, travel, &|_| 0., &|_| false)
    }
    fn row(key: usize, h: u32) -> Result<Node> {
        Ok(Node::leaf(100, h, Paint::Empty)?.keyed(key))
    }
    fn page(rows: Vec<(u32, Node)>) -> Result<Node> {
        Node::leaf(100, 200, Paint::Empty)?
            .keyed(1)
            .with_children(rows.into_iter().map(|(y, n)| (0, y, n)).collect())
    }
    #[test]
    fn new_content_waits_for_the_old_in_its_place() -> Result<()> {
        let out = Appear {
            ms: 100.,
            ..Appear::EXIT
        };
        let old = page(vec![(0, row(2, 40)?.leaving(out))])?;
        let new = page(vec![(10, row(3, 40)?), (120, row(4, 40)?)])?;
        let p = plan(&old, &new, 160.);
        assert_eq!(p.hold.get(&3), Some(&75.));
        assert_eq!(p.hold.get(&4), None, "clear of the old row");
        assert!(p.crowded.contains(&2));
        // Reduce motion: the old row's crossfade is 150 ms, whatever its own exit.
        assert_eq!(plan(&old, &new, 0.).hold.get(&3), Some(&112.5));
        // Already faded where it stands: nothing to wait for either.
        let faded = super::plan(&old, &new, 0., &|_| 0., &|id| id == 2);
        assert!(faded.hold.is_empty());
        // Gone at once, so nothing to wait for.
        let old = page(vec![(0, row(2, 40)?.leaving(Appear::NONE))])?;
        assert!(plan(&old, &new, 160.).hold.is_empty());
        Ok(())
    }
    #[test]
    fn new_content_waits_for_a_row_still_sliding_away() -> Result<()> {
        let old = page(vec![(0, row(2, 40)?)])?;
        let new = page(vec![(0, row(3, 40)?), (100, row(2, 40)?)])?;
        assert_eq!(plan(&old, &new, 160.).hold.get(&3), Some(&160.));
        // Reduce motion moves nothing.
        assert!(plan(&old, &new, 0.).hold.is_empty());
        Ok(())
    }
    #[test]
    fn a_row_past_the_edge_slides_with_the_ones_in_sight() -> Result<()> {
        let list = |y: u32| -> Result<Node> {
            let rows = Node::leaf(100, 600, Paint::Empty)?
                .keyed(8)
                .with_children(vec![(0, y, row(2, 40)?), (0, y + 60, row(3, 40)?)])?;
            page(vec![(0, rows.viewport(200)?.keyed(9))])
        };
        // Row 3 goes from in sight to past the edge, in step with row 2.
        let p = plan(&list(100)?, &list(150)?, 160.);
        assert!(p.leave.is_empty());
        assert!(plan(&list(150)?, &list(100)?, 160.).enter.is_empty());
        Ok(())
    }
    #[test]
    fn rows_out_of_sight_do_not_fly_the_whole_way() -> Result<()> {
        let scrolled = |y| -> Result<Node> {
            let rows = Node::leaf(100, 600, Paint::Empty)?
                .keyed(8)
                .with_children(vec![(0, y, row(2, 40)?)])?;
            page(vec![(0, rows.viewport(200)?.keyed(9))])
        };
        let (far, near) = (scrolled(500)?, scrolled(100)?);
        assert!(plan(&far, &near, 160.).enter.contains(&2));
        let back = plan(&near, &far, 160.);
        assert!(back.leave.contains(&2) && back.enter.is_empty());
        let still = plan(&far, &near, 0.);
        assert!(still.enter.is_empty() && still.leave.is_empty());
        // Scrolled down by 350 it is the other way round: 500 shows, 100 does not.
        let down = |old, new| {
            super::plan(
                old,
                new,
                160.,
                &|id| if id == 8 { 350. } else { 0. },
                &|_| false,
            )
        };
        assert!(down(&far, &near).leave.contains(&2));
        assert!(down(&near, &far).enter.contains(&2));
        // A page scrolled further than its new end shows that end (400), not nothing.
        let past = super::plan(&near, &far, 160., &|_| 9000., &|_| false);
        assert!(past.enter.contains(&2));
        Ok(())
    }
}

/// Hidden proof on a scrolling page: (first row of pixels, how many) of the one card,
/// frame by frame, while it moves through `stops`.
#[cfg(test)]
fn ride(scroll: f32, stops: [u32; 3]) -> windows::core::Result<Vec<Vec<(usize, usize)>>> {
    use crate::{Input, Kind, Motion, Preset, Scroll, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let page = |y| -> windows::core::Result<Node> {
        let white = Paint::Rect {
            argb: u32::MAX,
            radius: 0.,
            border: None,
        };
        let rows = Node::leaf(100, 600, Paint::Empty)?
            .keyed(8)
            .with_children(vec![(0, y, Node::leaf(40, 40, white)?.keyed(2))])?;
        Node::leaf(100, 200, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, rows.viewport(200)?.keyed(9))])
    };
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &page(stops[0])?, 100, false)?;
    let mut view = Scroll::attach(&host, 9, 8)?;
    view.drag_to(scroll)?;
    let mut observer = Observer::proof(&host)?;
    let mut watch = |host: &crate::Host, ms| -> windows::core::Result<Vec<(usize, usize)>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_press(|w, _, px| {
                let lit: Vec<usize> = px
                    .chunks_exact(w as usize * 4)
                    .enumerate()
                    .filter(|(_, row)| row[20 * 4 + 3] > 200)
                    .map(|(y, _)| y)
                    .collect();
                out.push((lit.first().copied().unwrap_or(999), lit.len()));
            })?;
        }
        Ok(out)
    };
    let mut seen = vec![watch(&host, 300)?];
    for y in &stops[1..] {
        host.animate_tree(page(*y)?, m)?;
        seen.push(watch(&host, 900)?);
    }
    Ok(seen)
}
/// A row that slid out of the page and comes back stands in its place again.
#[test]
fn a_row_that_left_the_page_comes_back_to_its_place() -> windows::core::Result<()> {
    let seen = ride(0., [100, 500, 100])?;
    let ends: Vec<_> = seen.iter().map(|s| s.last().copied()).collect();
    assert_eq!(
        ends,
        [Some((100, 40)), Some((999, 0)), Some((100, 40))],
        "{seen:?}"
    );
    Ok(())
}
/// Scrolled by 150, a card at 190 and at 250 is on screen both times: it slides there
/// and back and never blinks out.
#[test]
fn a_visible_card_on_a_scrolled_page_slides_and_never_blinks() -> windows::core::Result<()> {
    let seen = ride(150., [190, 250, 190])?;
    for (frames, end) in seen.iter().skip(1).zip([100, 40]) {
        assert_eq!(frames.last(), Some(&(end, 40)), "{seen:?}");
        assert!(frames.iter().all(|f| f.1 >= 39), "blinked out: {seen:?}");
        assert!(
            frames.iter().any(|f| (45..95).contains(&f.0)),
            "jumped: {seen:?}"
        );
    }
    Ok(())
}
