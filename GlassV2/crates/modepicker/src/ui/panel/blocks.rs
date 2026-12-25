//! Cleanup's bar: one block per kind that has something to free, wider = more. A tap asks.
use super::super::pages2::{clean_amount, clean_glyph};
use super::*;
use crate::extras::v2::Clean;

const H: u32 = 44;
const SPACE: u32 = 4;
const MIN: u32 = 32;
/// From this width a block has room for its size too.
const WIDE: u32 = 68;
/// Four keys per kind, whatever else shows: a block that goes does not rename the others.
const KEYS: usize = 40;

/// Block widths that fill `total`: `min` each, the rest shared by size, the rounding to the
/// biggest.
fn widths(bytes: &[u64], total: u32, gap: u32, min: u32) -> Vec<u32> {
    let n = bytes.len() as u32;
    let rest = total.saturating_sub(gap * n.saturating_sub(1) + min * n);
    let sum: u128 = bytes.iter().map(|b| u128::from(*b)).sum();
    let share = |b: u64| (u128::from(rest) * u128::from(b)).checked_div(sum);
    let mut w: Vec<u32> = bytes
        .iter()
        .map(|b| min + share(*b).unwrap_or(0) as u32)
        .collect();
    let left = rest - w.iter().map(|w| w - min).sum::<u32>();
    if let Some(i) = (0..bytes.len()).max_by_key(|i| bytes[*i]) {
        w[i] += left;
    }
    w
}

fn colour(c: Clean) -> u32 {
    match c {
        Clean::Temp => 0xffffad67,
        Clean::Shaders => 0xffbb91ff,
        Clean::Browsers => 0xff82baff,
        Clean::RecycleBin => 0xff64e5be,
        Clean::Installers => 0xffffce64,
    }
}

/// The bar, and where the rows start. Nothing (yet) to free: no bar.
pub(super) fn clean_blocks(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let t = c.t;
    if !m.more.settings.feature("cleanblocks") {
        return Ok(y);
    }
    let sizes = &m.more.v2.cleanup;
    let (kinds, bytes): (Vec<(usize, Clean)>, Vec<u64>) = (Clean::ALL.into_iter().enumerate())
        .filter_map(|(i, k)| Some(((i, k), sizes.get(&k).copied().filter(|b| *b > 0)?)))
        .unzip();
    if kinds.is_empty() {
        return Ok(y);
    }
    let mut x = PAD;
    for (((i, kind), bytes), w) in
        (kinds.into_iter().zip(&bytes)).zip(widths(&bytes, INNER, SPACE, MIN))
    {
        let id = KEYS + 4 * i;
        let tint = t.hue(colour(kind));
        let (off, on) = if t.light { (0x48, 0x70) } else { (0x3c, 0x60) };
        let fill = c.hover_fill(id, id + 1, alpha(tint, off), alpha(tint, on));
        c.rect_keyed(id + 1, [x, y, w, H], fill, 10., None)?;
        let icon = c.icon(clean_glyph(kind), 14., t.text)?;
        let (iw, ih) = icon.size();
        let amount = size(*bytes);
        let (tw, _) = c.measure(&amount, KEY)?;
        let shown = w >= WIDE && iw + 6 + tw + 12 <= w;
        let mut at = x + w.saturating_sub(iw + if shown { 6 + tw } else { 0 }) / 2;
        c.put(id + 2, at, y + H.saturating_sub(ih) / 2, icon);
        if shown {
            at += iw + 6;
            let label = c.label(&amount, KEY, tw, t.text)?;
            let lh = label.size().1;
            c.put(id + 3, at, y + H.saturating_sub(lh) / 2, label);
        }
        let name = format!("{}, {}", kind.title(), clean_amount(kind, *bytes));
        c.hit(id, [x, y, w, H], Act::CleanAsk(kind), &name, Role::Button)?;
        x += w + SPACE;
    }
    Ok(y + H + GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn block_widths_fill_the_bar_and_keep_the_minimum() {
        let fills = |b: &[u64]| {
            let w = widths(b, INNER, SPACE, MIN);
            assert_eq!(w.iter().sum::<u32>() + SPACE * (b.len() as u32 - 1), INNER);
            assert!(w.iter().all(|w| *w >= MIN), "{w:?}");
            w
        };
        let w = fills(&[1 << 40, 1, 2, 3, 4]);
        assert_eq!(w[1..], [MIN; 4], "the four small ones");
        let w = fills(&[100, 300]);
        assert!(w[1] - MIN > 2 * (w[0] - MIN), "wider = more: {w:?}");
        assert_eq!(fills(&[7]), [INNER]);
        fills(&[0, 0, 0]);
        assert!(widths(&[], INNER, SPACE, MIN).is_empty());
    }

    fn cleanup(sizes: &[(Clean, u64)]) -> Model {
        let mut m = model(true);
        m.view = View::Cleanup;
        m.more.v2.cleanup = sizes.iter().copied().collect();
        m
    }
    /// The bar's targets: (kind's key, x, width).
    fn bar(f: &Frame) -> Vec<(usize, u32, u32)> {
        (f.hits.iter().filter(|h| (KEYS..100).contains(&h.id)))
            .map(|h| (h.id, h.r[0], h.r[2]))
            .collect()
    }

    #[test]
    fn a_cleaned_block_goes_and_the_others_keep_their_keys() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let gb = 1u64 << 30;
        let all = cleanup(&[
            (Clean::Temp, 2 * gb),
            (Clean::Shaders, gb),
            (Clean::Browsers, 0),
            (Clean::Installers, gb / 4),
        ]);
        let before = render(&ui, t, &all, None, 0)?;
        assert_eq!(
            bar(&before).iter().map(|b| b.0).collect::<Vec<_>>(),
            [KEYS, KEYS + 4, KEYS + 16],
            "nothing to free, not read yet: no block"
        );
        assert!(before.outside.is_empty() && before.cut.is_empty());
        for (hit, kind) in (before.hits.iter().filter(|h| h.id >= KEYS && h.id < 100)).zip([
            Clean::Temp,
            Clean::Shaders,
            Clean::Installers,
        ]) {
            assert_eq!(hit.act, Act::CleanAsk(kind), "a tap asks");
        }
        let after = render(
            &ui,
            t,
            &cleanup(&[(Clean::Shaders, gb), (Clean::Installers, gb / 4)]),
            None,
            0,
        )?;
        let (b, a) = (bar(&before), bar(&after));
        assert_eq!([a[0].0, a[1].0], [b[1].0, b[2].0]);
        assert!(a[0].2 > b[1].2, "the rest share the room");
        // The rows keep their keys with and without the bar.
        let row = |f: &Frame| {
            (f.hits.iter())
                .rfind(|h| h.act == Act::CleanAsk(Clean::Temp))
                .map(|h| h.id)
        };
        let mut off = all.clone();
        let off_key = "feature_cleanblocks".to_owned();
        off.more.settings.values.insert(off_key, "0".into());
        let plain = render(&ui, t, &off, None, 0)?;
        for f in [&after, &plain, &render(&ui, t, &cleanup(&[]), None, 0)?] {
            assert_eq!(row(f), row(&before));
        }
        assert!(bar(&plain).is_empty());
        // A block that stays is the same layer, so it slides and grows to its new place.
        let mut host = ui.host(glass_ui::Kind::Popup, &before.tree, 0, false)?;
        let speed = |_: &str| None;
        let preset = glass_ui::Preset::Default;
        let motion = glass_ui::Motion::resolve(preset, "menus", speed, true, false, false);
        let was = host.layer(KEYS + 4)?.clone();
        host.animate_tree(after.tree.clone(), motion)?;
        assert_eq!(host.layer(KEYS + 4)?, &was);
        Ok(())
    }

    #[test]
    fn every_block_shows_on_glass_light_and_dark() -> R {
        let ui = Ui::new_proof()?;
        let all: Vec<_> = Clean::ALL.iter().map(|k| (*k, 700u64 << 20)).collect();
        for light in [false, true] {
            let f = render(&ui, Theme::new(light), &cleanup(&all), None, 0)?;
            assert_eq!(bar(&f).len(), 5);
            assert!(f.cut.is_empty() && f.outside.is_empty());
        }
        Ok(())
    }
}
