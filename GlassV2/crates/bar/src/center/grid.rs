//! Layout stays in work-area DIP. Each extent plus its gutter is a whole number of cells.
use super::*;
pub const GAP: i32 = 12;
const STEP: i32 = 24;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tile {
    pub kind: usize,
    pub size: usize,
    pub x: i32,
    pub y: i32,
}
impl Tile {
    pub fn extent(self) -> [i32; 2] {
        [[228, 156], [276, 180], [348, 228]][self.size]
    }
    fn overlaps(self, b: Self) -> bool {
        let [w, h] = self.extent();
        let [bw, bh] = b.extent();
        self.x < b.x + bw + GAP
            && b.x < self.x + w + GAP
            && self.y < b.y + bh + GAP
            && b.y < self.y + h + GAP
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub origin: [i32; 2],
    pub width: i32,
    pub height: i32,
    pub percent: i32,
}
impl Area {
    pub fn read() -> Result<Self> {
        let r = desktop::work_area()?;
        let percent = preview::display().percent as i32;
        Ok(Self {
            origin: [r.left, r.top],
            width: (r.right - r.left) * 100 / percent,
            height: (r.bottom - r.top) * 100 / percent - 100,
            percent,
        })
    }
    pub fn logical(self, px: [i32; 2]) -> [i32; 2] {
        [
            (px[0] - self.origin[0]) * 100 / self.percent,
            (px[1] - self.origin[1]) * 100 / self.percent,
        ]
    }
    pub fn pixel(self, t: Tile) -> [i32; 2] {
        [
            self.origin[0] + t.x * self.percent / 100,
            self.origin[1] + t.y * self.percent / 100,
        ]
    }
    pub(super) fn snapped(self, t: Tile) -> Tile {
        let [w, h] = t.extent();
        let snap = |at: i32, limit: i32| {
            ((at.max(0) + STEP / 2) / STEP).clamp(1, (limit / STEP - 1).max(1)) * STEP
        };
        let x = snap(t.x, self.width - w);
        let y = snap(t.y, self.height - h);
        Tile { x, y, ..t }
    }
    pub(super) fn free(self, t: Tile, others: &[Tile]) -> Option<Tile> {
        let [w, h] = t.extent();
        if w + 2 * STEP > self.width || h + 2 * STEP > self.height {
            return None;
        }
        let Tile { x, y, .. } = self.snapped(t);
        let fits = |candidate: Tile| !others.iter().any(|other| candidate.overlaps(*other));
        let target = Tile { x, y, ..t };
        if fits(target) {
            return Some(target);
        }
        let mut best = None;
        let mut distance = i64::MAX;
        for row in 1..(self.height - h) / STEP {
            for col in 1..(self.width - w) / STEP {
                let v = Tile {
                    x: col * STEP,
                    y: row * STEP,
                    ..t
                };
                let d = i64::from(v.x - x).pow(2) + i64::from(v.y - y).pow(2);
                if d < distance && fits(v) {
                    distance = d;
                    best = Some(v)
                }
            }
        }
        best
    }
    pub fn arrange(self, requested: &[Tile]) -> Vec<Tile> {
        let mut result = vec![];
        for t in requested {
            if let Some(pos) = self.free(*t, &result) {
                result.push(pos)
            }
        }
        result
    }
    pub fn resize(self, tiles: &mut Vec<Tile>, i: usize, size: usize) {
        let mut next = tiles.clone();
        let t = next[i];
        let mut bottom = t.y + t.extent()[1];
        next[i].size = size;
        let delta = next[i].extent()[1] - t.extent()[1];
        let mut below: Vec<_> = next
            .iter_mut()
            .filter(|v| v.x == t.x && v.y >= bottom)
            .collect();
        below.sort_by_key(|v| v.y);
        for item in below {
            if item.y - bottom > 96 {
                break;
            }
            bottom = item.y + item.extent()[1];
            item.y += delta;
        }
        next.swap(0, i);
        let mut fixed = self.arrange(&next);
        if fixed.len() == tiles.len() {
            fixed.swap(0, i);
            *tiles = fixed
        }
    }
}
pub fn show(host: &Host, t: Tile, area: Area, dim: bool) -> Result<()> {
    host.desktop(area.pixel(t), dim)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gutters_chains_and_repair() {
        let a = Area {
            origin: [60, 18],
            width: 1200,
            height: 900,
            percent: 150,
        };
        let first = Tile {
            kind: 0,
            x: 13,
            y: 24,
            size: 0,
        };
        let t = |y| Tile { y, ..first };
        let mut row = a.arrange(&[first, t(192), t(480)]);
        assert_eq!(row[0].x, 24);
        assert_eq!(row[1].y - row[0].y - row[0].extent()[1], 12);
        a.resize(&mut row, 0, 1);
        assert_eq!(row[1].y, 216);
        assert_eq!(row[2].y, 480);
        let mut pair = a.arrange(&[Tile { x: 264, ..first }, first]);
        a.resize(&mut pair, 1, 2);
        assert_eq!(pair[1].x, 24);
        assert!(!pair[0].overlaps(pair[1]));
        assert_eq!(a.logical(a.pixel(row[0])), [24, 24]);
        let smaller = Area {
            width: 540,
            height: 580,
            percent: 200,
            ..a
        };
        let repaired = smaller.arrange(&[first, first, first, t(890)]);
        assert_eq!(repaired.len(), 4);
        for (i, v) in repaired.iter().enumerate() {
            assert_eq!(v.x % 24 + v.y % 24, 0);
            assert!(v.y + v.extent()[1] <= 580);
            assert!(!repaired[..i].iter().any(|other| v.overlaps(*other)));
        }
    }
}
