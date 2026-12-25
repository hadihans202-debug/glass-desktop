//! Where a sheet's field is, for glass-ui's `type_in_with`.
use glass_ui::Node;
pub use glass_ui::{TypeEnd as End, type_in_with};

/// `id`'s rectangle in `tree` (DIP), found with the tree's own hit test.
pub fn bounds(tree: &Node, id: usize) -> Option<[i32; 4]> {
    let (w, h) = tree.size();
    let hits = |x: i32, y: i32| tree.hit(x, y, &[id]) == Some(id);
    // Fields are at least 28 DIP tall and 100 wide: an 8-DIP grid always lands inside.
    let (x, y) = (4..h as i32)
        .step_by(8)
        .flat_map(|y| (4..w as i32).step_by(8).map(move |x| (x, y)))
        .find(|&(x, y)| hits(x, y))?;
    let edge = |dx: i32, dy: i32| {
        let mut n = 0;
        while n < 2000 && hits(x + dx * (n + 1), y + dy * (n + 1)) {
            n += 1;
        }
        n
    };
    let (left, right, up, down) = (edge(-1, 0), edge(1, 0), edge(0, -1), edge(0, 1));
    Some([x - left, y - up, left + right + 1, up + down + 1])
}
