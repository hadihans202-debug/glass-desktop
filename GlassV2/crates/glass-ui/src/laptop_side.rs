//! The laptop's left side as a small flat drawing: which socket something was just plugged into.
use crate::{Appear, Node, Paint};
use windows::core::Result;

/// Drawn size: the 76 x 8 slab with room for the glow.
pub const LAPTOP_SIDE: (u32, u32) = (76, 16);
/// x and width per socket from the back (the hinge is on the left, as seen from that side):
/// charger, HDMI, USB-C, USB-A, headphones. Order from reviews; sizes are a drawing.
const SOCKETS: [(u32, u32); 5] = [(8, 6), (19, 8), (32, 6), (43, 8), (56, 4)];

/// `ink` draws the slab, `accent` the lit socket. Keys `key` to `key + 1`; the glow comes in after the slab.
pub fn laptop_side(lit: Option<usize>, ink: u32, accent: u32, key: usize) -> Result<Node> {
    let rect = |w, h, argb, radius| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius,
                border: None,
            },
        )
    };
    let faint = |argb: u32, alpha: u32| argb & 0xffffff | alpha << 24;
    let slab = (0, 4, rect(76, 8, faint(ink, 0x59), 3.)?);
    let mut parts = vec![slab];
    for (x, w) in SOCKETS {
        parts.push((
            x,
            6,
            rect(w, 4, faint(0, 0xb3), if w == 4 { 2. } else { 1. })?,
        ));
    }
    if let Some(&(x, w)) = lit.and_then(|i| SOCKETS.get(i)) {
        let glow = rect(w + 10, 14, faint(accent, 0x59), 7.)?
            .keyed(key + 1)
            .entering(Appear {
                ms: 250.,
                delay: 150.,
                scale: 0.6,
                ..Appear::ENTER
            })
            .with_children(vec![(5, 5, rect(w, 4, accent, 2.)?)])?;
        parts.push((x - 5, 1, glow));
    }
    Node::leaf(LAPTOP_SIDE.0, LAPTOP_SIDE.1, Paint::Empty)?
        .keyed(key)
        .with_children(parts)
}

#[test]
fn only_the_asked_socket_is_lit() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let blue = |lit| -> Result<Vec<usize>> {
        let px = ui.offscreen(&laptop_side(lit, 0xffffffff, 0xff0a84ff, 10)?, 200)?;
        let at = |(x, w): (u32, u32)| {
            let i = ((16 * 152 + 2 * x + w) * 4) as usize;
            px[i] > 200 && px[i + 2] < 60
        };
        Ok((0..5).filter(|&i| at(SOCKETS[i])).collect())
    };
    assert!(blue(None)?.is_empty() && blue(Some(9))?.is_empty());
    for i in 0..5 {
        assert_eq!(blue(Some(i))?, [i]);
    }
    Ok(())
}
