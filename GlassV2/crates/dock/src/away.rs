//! The Dock reserves no screen space: it slides away while an app window covers its spot (a
//! maximised one, say) and comes back while the pointer touches the screen edge beside it or
//! rests on it, for 0.8 s after (V1 Dock.Watch).
use glass_core::dock::Edge;
use std::time::{Duration, Instant};

const KEEP: Duration = Duration::from_millis(800);
/// How often the pointer is looked at while something covers the Dock and it moves, or the Dock
/// is kept up for it.
pub(super) const POLL: Duration = Duration::from_millis(100);
/// At rest a raw-mouse wake ends the wait at once; touch and pen send none and wait it out.
pub(super) const REST: Duration = Duration::from_secs(1);
/// Cover checks follow window changes, at most this often (a window being dragged).
pub(super) const RECHECK: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct Away {
    pub hidden: bool,
    keep_until: Option<Instant>,
}
impl Away {
    /// Some(true): slide away; Some(false): slide back; None: as it is. `spot` and `screen`
    /// are [x, y, w, h] in physical px; `busy`: hovered, pressed or a popup open.
    pub fn step(
        &mut self,
        now: Instant,
        covered: bool,
        pointer: [i32; 2],
        [spot, screen]: [[i32; 4]; 2],
        edge: Edge,
        busy: bool,
    ) -> Option<bool> {
        let (edge_touch, over) = touch(pointer, spot, screen, edge);
        if edge_touch || (over && !self.hidden) || busy {
            self.keep_until = Some(now + KEEP);
        }
        let hide = covered && self.keep_until.is_none_or(|t| now > t);
        (hide != self.hidden).then(|| {
            self.hidden = hide;
            hide
        })
    }
    /// Kept up for now (the next step decides once that ends).
    pub fn waiting(&self, now: Instant) -> bool {
        self.keep_until.is_some_and(|t| now <= t)
    }
}
/// (the pointer at the very screen edge beside the Dock, the pointer over the Dock)
fn touch(
    [x, y]: [i32; 2],
    [sx, sy, sw, sh]: [i32; 4],
    [ox, oy, ow, oh]: [i32; 4],
    edge: Edge,
) -> (bool, bool) {
    if edge == Edge::Bottom {
        // The whole bottom edge brings it back, as on macOS; only its own width keeps it up.
        let at_edge = x >= ox && x < ox + ow && y >= oy + oh - 2;
        return (at_edge, x >= sx && x <= sx + sw && y >= sy);
    }
    let along = y >= sy && y <= sy + sh;
    // (bounded on the far side too: a screen beside this one starts right past the edge)
    match edge {
        Edge::Left => (
            along && x >= ox && x <= ox + 1,
            along && x >= ox && x < sx + sw,
        ),
        _ => (
            along && x >= ox + ow - 2 && x < ox + ow,
            along && x >= sx && x < ox + ow,
        ),
    }
}
/// The tiles' bounding box, `pad` px wider on every side: what a window must overlap to cover it.
pub(super) fn spot(tiles: impl Iterator<Item = [i32; 4]>, pad: i32) -> Option<[i32; 4]> {
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for [x, y, w, h] in tiles {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x + w), b.max(y + h));
    }
    (l <= r).then(|| [l - pad, t - pad, r - l + 2 * pad, b - t + 2 * pad])
}

/// When the plate's rim shows the wallpaper: 300 ms after windows came to rest, and never while
/// one lies behind the plate.
pub(super) struct Rim {
    /// The last window change.
    pub moved: Instant,
}
impl Rim {
    /// `Ok`: whether the rim shows the wallpaper; `Err`: look again after this long.
    pub fn look(&self, now: Instant, covered: bool) -> Result<bool, Duration> {
        match glass_ui::backing_step(covered, now.saturating_duration_since(self.moved)) {
            glass_ui::Backing::Hide => Ok(false),
            glass_ui::Backing::Show => Ok(true),
            glass_ui::Backing::Wait(rest) => Err(rest),
        }
    }
}
#[test]
fn the_rim_waits_for_rest_and_asks_for_one_look() {
    let moved = Instant::now();
    let rim = Rim { moved };
    let at = |n| moved + Duration::from_millis(n);
    assert_eq!(rim.look(at(0), true), Ok(false), "a window behind: at once");
    assert_eq!(rim.look(at(100), false), Err(Duration::from_millis(200)));
    assert_eq!(rim.look(at(300), false), Ok(true));
    // Only at rest: not between flight frames, and not while it slides away.
    let source = include_str!("lib.rs");
    let pass = &source[source.find("\nfn run_once()").expect("the loop")..];
    assert!(pass.contains(
        "if calm && !s.away && s.leaving.is_none() {\n                    match rim.look("
    ));
}

#[test]
fn slides_away_when_covered_and_back_at_the_edge() {
    let screen = [0, 0, 1920, 1080];
    let spot = [700, 900, 520, 80];
    let rest = [960, 500];
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let mut a = Away::default();
    let mut step = |at, covered, pointer, busy| {
        a.step(ms(at), covered, pointer, [spot, screen], Edge::Bottom, busy)
    };
    assert_eq!(step(0, false, rest, false), None, "nothing over it: stays");
    assert_eq!(
        step(10, true, rest, false),
        Some(true),
        "a maximised window: away"
    );
    assert_eq!(
        step(12, true, [1920, 1079], false),
        None,
        "the next screen's edge"
    );
    assert_eq!(
        step(20, true, [100, 1079], false),
        Some(false),
        "anywhere on the bottom edge"
    );
    assert_eq!(step(821, true, rest, false), Some(true), "and away");
    assert_eq!(
        step(30, true, [960, 1079], false),
        Some(false),
        "the edge under it: back"
    );
    assert_eq!(
        step(500, true, [960, 950], false),
        None,
        "resting on it keeps it"
    );
    assert_eq!(
        step(900, true, rest, false),
        None,
        "0.8 s grace after leaving"
    );
    assert_eq!(step(1400, true, rest, false), Some(true), "then away again");
    assert_eq!(
        step(1500, true, [960, 950], false),
        None,
        "hidden: being over its spot isn't enough"
    );
    assert_eq!(
        step(1600, false, rest, false),
        Some(false),
        "window gone: back"
    );
    assert_eq!(
        step(1700, true, rest, true),
        None,
        "a popup open keeps it up"
    );
}
#[test]
fn side_docks_touch_their_own_edge() {
    let screen = [0, 0, 1920, 1080];
    let left = [0, 300, 80, 480];
    assert_eq!(touch([0, 500], left, screen, Edge::Left), (true, true));
    assert_eq!(
        touch([0, 100], left, screen, Edge::Left),
        (false, false),
        "beside, not along"
    );
    let right = [1840, 300, 80, 480];
    assert_eq!(touch([1919, 500], right, screen, Edge::Right), (true, true));
    assert_eq!(
        touch([1920, 500], right, screen, Edge::Right),
        (false, false),
        "the next screen"
    );
    assert_eq!(
        spot([[10, 20, 30, 40], [50, 20, 30, 40]].into_iter(), 5),
        Some([5, 15, 80, 50])
    );
    assert_eq!(spot(std::iter::empty(), 5), None);
}
