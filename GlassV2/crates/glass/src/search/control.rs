//! The switch, slider and mode dot that Spotlight's rows and cards share.
use super::*;

pub(super) const SLIDER_H: u32 = 28;
const KNOB: u32 = 18;

/// `on` as Settings draws it, 40 by 24. `bar`: it lies on the accent bar. The knob is `key + 1`.
pub(super) fn switch(on: bool, key: usize, t: &Theme, bar: bool) -> Result<Node> {
    let track = match (on, bar) {
        (true, false) => t.accent,
        (true, true) => 0x8cffffff,
        (false, true) => 0x40ffffff,
        (false, false) => t.control,
    };
    let knob = rect(20, 20, 10., 0xffffffff)?.keyed(key + 1);
    Ok(rect(40, 24, 12., track)?.keyed(key).with_children(vec![(
        if on { 18 } else { 2 },
        2,
        knob,
    )])?)
}
/// A slider `width` wide at `value` (0 to 1), with a small `mark` where the words ask to go.
pub(super) fn slider(
    width: u32,
    value: f32,
    key: usize,
    t: &Theme,
    bar: bool,
    mark: Option<f32>,
) -> Result<Node> {
    let value = value.clamp(0., 1.);
    let (track, fill) = match bar {
        true => (0x59ffffff, 0xffffffff),
        false => (t.faint, t.accent),
    };
    let x = |v: f32| (v * (width - KNOB) as f32).round() as u32;
    // Ends at the knob's middle and resizes on the knob's spring (a fill would jump there).
    let full = rect(x(value) + KNOB / 2, 6, 3., fill)?.keyed(key + 1);
    let mut parts = vec![(0, 11, rect(width, 6, 3., track)?), (0, 11, full)];
    if let Some(mark) = mark {
        parts.push((
            x(mark.clamp(0., 1.)) + KNOB / 2 - 1,
            7,
            rect(2, 14, 1., fill)?,
        ));
    }
    let knob = rect(KNOB, KNOB, 9., 0xffffffff)?.keyed(key + 2);
    parts.push((x(value), 5, knob));
    Ok(Node::leaf(width, SLIDER_H, Paint::Empty)?
        .keyed(key)
        .with_children(parts)?)
}
/// Where a pointer at `x` (window units) stands on a slider that starts at `left`, 0 to 1.
pub(super) fn part_at(x: f32, left: u32, width: u32) -> f32 {
    ((x - (left + KNOB / 2) as f32) / (width - KNOB) as f32).clamp(0., 1.)
}
/// A mode's dot: filled while the mode is the one in use.
pub(super) fn dot(on: bool, key: usize, t: &Theme, bar: bool) -> Result<Node> {
    let ring = if bar { 0xffffffff } else { t.muted };
    let inner = match (on, bar) {
        (true, true) => 0xffffffff,
        (true, false) => t.accent,
        _ => 0,
    };
    let fill = Node::leaf(
        8,
        8,
        Paint::Rect {
            argb: inner,
            radius: 4.,
            border: None,
        },
    )?
    .keyed(key + 1);
    Ok(Node::leaf(
        16,
        16,
        Paint::Rect {
            argb: 0,
            radius: 8.,
            border: Some(ring),
        },
    )?
    .keyed(key)
    .with_children(vec![(4, 4, fill)])?)
}

#[test]
fn a_pointer_on_a_slider_reads_its_place() {
    assert_eq!(part_at(100., 100, 218), 0.);
    assert_eq!(part_at(209., 100, 218), 0.5);
    assert_eq!(part_at(999., 100, 218), 1.);
}
