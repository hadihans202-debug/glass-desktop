//! The battery log's health card: percent of design over the months, first and today.
use super::*;
use crate::stats::day_text;
use std::time::SystemTime;

const H: u32 = 108;
const PLOT_H: u32 = 48;
/// Taken with or without the card, so the rows under it keep their keys.
const KEYS: usize = 5;

/// Each reading as the middle one of itself and its neighbours: one odd week draws no spike.
fn smooth(h: &[(u32, u8)]) -> Vec<(u32, u8)> {
    let mut out = h.to_vec();
    for (i, w) in h.windows(3).enumerate() {
        let mut v = [w[0].1, w[1].1, w[2].1];
        v.sort_unstable();
        out[i + 1].1 = v[1];
    }
    out
}

/// By day (gaps happen), over 100 % drawn at 100.
fn line(h: &[(u32, u8)], w: u32) -> Vec<(f32, f32)> {
    let h = smooth(h);
    let (Some(first), Some(last)) = (h.first(), h.last()) else {
        return Vec::new();
    };
    let days = (last.0 - first.0).max(1) as f32;
    let lowest = h.iter().map(|p| p.1).min().unwrap_or(100);
    let low = f32::from(lowest.saturating_sub(5).min(70));
    h.iter()
        .map(|&(day, pct)| {
            (
                1. + (w as f32 - 2.) * (day - first.0) as f32 / days,
                1. + (PLOT_H as f32 - 2.) * (100. - f32::from(pct.min(100))) / (100. - low),
            )
        })
        .collect()
}

pub(super) fn health_card(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let on = m.more.settings.feature("healthlog");
    let history = m.stats.health_history().filter(|_| on);
    let Some((h, (first, last))) = history.and_then(|h| Some((h, (h.first()?, h.last()?)))) else {
        for _ in 0..KEYS {
            c.key();
        }
        return Ok(y);
    };
    let t = c.t;
    let (x, w) = (PAD + 14, INNER - 28);
    c.rect(PAD, y, INNER, H, t.card, 14.)?;
    c.text_mid(x, y + 8, w, 20, "Battery health", MENU_BOLD, t.text)?;
    let ink = t.ink(GREEN);
    let (pw, ph, px) = line_image(w, PLOT_H, &line(h, w), ink, alpha(ink, 0x30), &[], 2);
    c.image([x, y + 32, w, PLOT_H], pw, ph, px)?;
    let ty = y + 32 + PLOT_H + 4;
    let since = format!(
        "First {}% ({})",
        first.1,
        day_text(first.0, SystemTime::now())
    );
    c.text_mid(x, ty, w / 2, 16, &since, TAG, t.muted)?;
    let today = m.stats.health_pct().unwrap_or(last.1);
    c.text_right(
        x + w,
        ty,
        w / 2,
        16,
        &format!("Today {today}%"),
        TAG,
        t.text,
    )?;
    Ok(y + H + GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    use std::sync::Arc;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn the_line_goes_by_day_and_skips_one_odd_week() {
        let h = [(0, 104), (7, 96), (14, 60), (21, 95), (70, 94)];
        assert_eq!(smooth(&h).map_percent(), [104, 96, 95, 94, 94]);
        let p = line(&h, 102);
        assert_eq!(p[0], (1., 1.), "over 100 is drawn at 100");
        assert_eq!(p[4].0, 101.);
        assert!((p[1].0 - 11.).abs() < 0.01, "7 of 70 days");
        assert!(p.iter().all(|p| (1.0..PLOT_H as f32).contains(&p.1)));
    }
    trait Percents {
        fn map_percent(&self) -> Vec<u8>;
    }
    impl Percents for Vec<(u32, u8)> {
        fn map_percent(&self) -> Vec<u8> {
            self.iter().map(|p| p.1).collect()
        }
    }

    #[test]
    fn the_card_shows_with_history_and_keeps_the_rows() -> R {
        let ui = Ui::new_proof()?;
        let mut m = model(false);
        m.view = View::Session;
        // (Room for both cards: nothing scrolls.)
        m.max_h = 1300;
        let shown = |m: &Model| -> Result<(u32, usize)> {
            let mut high = 0;
            let mut id = 0;
            for light in [false, true] {
                let f = render(&ui, Theme::new(light), m, None, 0)?;
                assert!(f.cut.is_empty() && f.outside.is_empty(), "{:?}", f.cut);
                high = f.card[3];
                id = f.find(&Act::PickRun(0)).map_or(0, |h| h.id);
            }
            Ok((high, id))
        };
        let (plain, row) = shown(&m)?;
        m.stats.health = Arc::new((0..9).map(|w| (20_000 + 7 * w, 96 - w as u8 / 3)).collect());
        assert_eq!(shown(&m)?, (plain + H + GAP, row));
        let key = "feature_healthlog".to_owned();
        m.more.settings.values.insert(key.clone(), "0".into());
        assert_eq!(shown(&m)?, (plain, row), "switched off");
        m.more.settings.values.remove(&key);
        // No battery reading and no run: the last logged percent still shows.
        m.stats.runs = Arc::default();
        m.stats.battery = None;
        let with = shown(&m)?.0;
        m.stats.health = Arc::default();
        assert_eq!(with, shown(&m)?.0 + H + GAP);
        Ok(())
    }
}
