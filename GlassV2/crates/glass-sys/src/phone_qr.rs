//! QR codes for a phone's camera: the encoder (byte mode, error level M, versions 1 to 10), and
//! the join code of this laptop's own Mobile hotspot. The hotspot is only read here, never
//! started, stopped or changed, and its password goes nowhere but into the code.
use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
use windows::Networking::{
    Connectivity::NetworkInformation,
    NetworkOperators::{NetworkOperatorTetheringManager, TetheringOperationalState},
};

/// Per version at level M: codewords in all, check codewords per block, blocks.
const SIZES: [(usize, usize, usize); 10] = [
    (26, 10, 1),
    (44, 16, 1),
    (70, 26, 1),
    (100, 18, 2),
    (134, 24, 2),
    (172, 16, 4),
    (196, 18, 4),
    (242, 22, 4),
    (292, 22, 5),
    (346, 26, 5),
];
/// Where the small squares stand (both ways), per version.
const SQUARES: [&[usize]; 10] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
    &[6, 26, 46],
    &[6, 28, 50],
];
/// The empty edge a code needs, in modules.
const QUIET: usize = 4;

/// A finished code. No `Debug`: it may hold a password.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    size: usize,
    dark: Vec<bool>,
}
impl Code {
    /// The code on white with its empty edge, `side` pixels square: premultiplied BGRA, every
    /// module the same whole number of pixels.
    pub fn picture(&self, side: u32) -> Vec<u8> {
        let side = side as usize;
        let k = (side / (self.size + 2 * QUIET)).max(1);
        let edge = side.saturating_sub(self.size * k) / 2;
        let at = |v: usize| {
            v.checked_sub(edge)
                .map(|v| v / k)
                .filter(|v| *v < self.size)
        };
        let mut out = vec![255; side * side * 4];
        for y in 0..side {
            for x in 0..side {
                if let (Some(x1), Some(y1)) = (at(x), at(y))
                    && self.dark[y1 * self.size + x1]
                {
                    out[(y * side + x) * 4..][..3].fill(0);
                }
            }
        }
        out
    }
}

/// Whether `text` fits the largest code (version 10: 213 bytes).
pub fn fits(text: &str) -> bool {
    text.len() <= 213
}
/// The code for `text`; None: too long for version 10.
// shortcut: UTF-8 with no character-set mark, which phones guess right; add an ECI header if one
// ever shows accents wrong.
pub fn encode(text: &str) -> Option<Code> {
    let words = SIZES
        .iter()
        .map(|(all, check, blocks)| all - check * blocks);
    let (version, room) = (1..).zip(words).find(|(version, room)| {
        let head = if *version < 10 { 2 } else { 3 };
        // (4 bits of mode, 8 or 16 of length: 1.5 or 2.5 bytes)
        text.len() + head <= *room
    })?;
    let mut grid = Grid::new(version);
    grid.fill(&codewords(text.as_bytes(), version, room));
    let masked = (0..8).map(|mask| grid.masked(mask));
    let best = masked.min_by_key(penalty)?;
    Some(Code {
        size: best.size,
        dark: best.dark,
    })
}

/// Mode, length, the bytes and the filling, then the blocks with their check words, interleaved.
fn codewords(bytes: &[u8], version: usize, room: usize) -> Vec<u8> {
    let mut bits = vec![];
    let mut put = |value: usize, n: usize| bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    put(0b0100, 4);
    put(bytes.len(), if version < 10 { 8 } else { 16 });
    for b in bytes {
        put(usize::from(*b), 8);
    }
    // The end mark: four zeros, which here always end on a whole byte.
    put(0, 4);
    let mut data: Vec<u8> = (bits.chunks(8))
        .map(|c| c.iter().fold(0, |v, bit| v << 1 | u8::from(*bit)))
        .collect();
    data.extend([0xec, 0x11].iter().cycle().take(room - data.len()));
    let (all, check, blocks) = SIZES[version - 1];
    let (short, long) = (room / blocks, room % blocks);
    let mut parts = vec![];
    let mut rest = &data[..];
    for i in 0..blocks {
        // The longer blocks come last.
        let (part, more) = rest.split_at(short + usize::from(i >= blocks - long));
        parts.push((part, checks(part, check)));
        rest = more;
    }
    let mut out = Vec::with_capacity(all);
    for i in 0..=short {
        out.extend(parts.iter().filter_map(|p| p.0.get(i)));
    }
    for i in 0..check {
        out.extend(parts.iter().map(|p| p.1[i]));
    }
    out
}
/// Product in the code's field (GF(256), 0x11d).
fn times(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0, |z: u8, i| {
        (z << 1) ^ ((z >> 7) * 0x1d) ^ ((b >> i & 1) * a)
    })
}
/// The `n` Reed-Solomon check words of a block.
fn checks(data: &[u8], n: usize) -> Vec<u8> {
    let mut divisor = vec![0; n];
    divisor[n - 1] = 1;
    let mut root = 1;
    for _ in 0..n {
        for i in 0..n {
            divisor[i] = times(divisor[i], root) ^ divisor.get(i + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    let mut out = vec![0; n];
    for b in data {
        let k = b ^ out[0];
        out.rotate_left(1);
        out[n - 1] = 0;
        for (o, d) in out.iter_mut().zip(&divisor) {
            *o ^= times(*d, k);
        }
    }
    out
}
/// The 15 format bits: level M (00), the mask, their check bits.
fn format_bits(mask: usize) -> usize {
    let rem = (0..10).fold(mask, |r, _| (r << 1) ^ ((r >> 9) * 0x537));
    (mask << 10 | rem) ^ 0x5412
}
/// The 18 version bits (version 7 and up).
fn version_bits(version: usize) -> usize {
    let rem = (0..12).fold(version, |r, _| (r << 1) ^ ((r >> 11) * 0x1f25));
    version << 12 | rem
}
fn flips(mask: usize, x: usize, y: usize) -> bool {
    0 == match mask {
        0 => (x + y) % 2,
        1 => y % 2,
        2 => x % 3,
        3 => (x + y) % 3,
        4 => (x / 3 + y / 2) % 2,
        5 => x * y % 2 + x * y % 3,
        6 => (x * y % 2 + x * y % 3) % 2,
        _ => ((x + y) % 2 + x * y % 3) % 2,
    }
}
#[derive(Clone)]
struct Grid {
    size: usize,
    dark: Vec<bool>,
    /// Finders, timing, format and version: no data and no mask there.
    fixed: Vec<bool>,
}
impl Grid {
    fn new(version: usize) -> Self {
        let size = version * 4 + 17;
        let mut g = Self {
            size,
            dark: vec![false; size * size],
            fixed: vec![false; size * size],
        };
        for i in 0..size {
            g.fix(6, i, i % 2 == 0);
            g.fix(i, 6, i % 2 == 0);
        }
        for [cx, cy] in [[3, 3], [size - 4, 3], [3, size - 4]] {
            // (with the light line round it, as far as the code goes)
            for y in (cy.saturating_sub(4)..=cy + 4).filter(|v| *v < size) {
                for x in (cx.saturating_sub(4)..=cx + 4).filter(|v| *v < size) {
                    let ring = x.abs_diff(cx).max(y.abs_diff(cy));
                    g.fix(x, y, ring != 2 && ring != 4);
                }
            }
        }
        let at = SQUARES[version - 1];
        for (i, cy) in at.iter().enumerate() {
            for (j, cx) in at.iter().enumerate() {
                let last = at.len() - 1;
                if [(0, 0), (0, last), (last, 0)].contains(&(i, j)) {
                    continue;
                }
                for y in cy - 2..=cy + 2 {
                    for x in cx - 2..=cx + 2 {
                        g.fix(x, y, x.abs_diff(*cx).max(y.abs_diff(*cy)) != 1);
                    }
                }
            }
        }
        if version >= 7 {
            let bits = version_bits(version);
            for i in 0..18 {
                let (a, b) = (size - 11 + i % 3, i / 3);
                g.fix(a, b, bits >> i & 1 == 1);
                g.fix(b, a, bits >> i & 1 == 1);
            }
        }
        // Holds the format's places until a mask is chosen.
        g.format(0);
        g
    }
    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }
    fn format(&mut self, mask: usize) {
        let bits = format_bits(mask);
        let n = self.size;
        for i in 0..15 {
            let on = bits >> i & 1 == 1;
            // Round the first finder.
            let (x, y) = match i {
                0..=5 => (8, i),
                6 => (8, 7),
                7 => (8, 8),
                8 => (7, 8),
                _ => (14 - i, 8),
            };
            self.fix(x, y, on);
            // Shared by the two others.
            let (x, y) = if i < 8 {
                (n - 1 - i, 8)
            } else {
                (8, n - 15 + i)
            };
            self.fix(x, y, on);
        }
        self.fix(8, n - 8, true);
    }
    /// The words go up and down in columns of two, from the right.
    fn fill(&mut self, words: &[u8]) {
        let n = self.size;
        let mut bits = (words.iter()).flat_map(|w| (0..8).rev().map(move |i| w >> i & 1 == 1));
        let mut right = n - 1;
        let mut up = true;
        loop {
            for step in 0..n {
                let y = if up { n - 1 - step } else { step };
                for x in [right, right - 1] {
                    if !self.fixed[y * n + x] {
                        // (what is left over at the end stays light)
                        self.dark[y * n + x] = bits.next().unwrap_or(false);
                    }
                }
            }
            up = !up;
            right = match right {
                1 => return,
                // Over the timing column.
                8 => 5,
                _ => right - 2,
            };
        }
    }
    fn masked(&self, mask: usize) -> Self {
        let mut g = self.clone();
        for i in 0..g.dark.len() {
            g.dark[i] ^= !g.fixed[i] && flips(mask, i % g.size, i / g.size);
        }
        g.format(mask);
        g
    }
}
/// How hard a code is to read: long runs, blocks, finder look-alikes, too much of one shade.
fn penalty(g: &Grid) -> usize {
    let n = g.size;
    let at = |x: usize, y: usize| g.dark[y * n + x];
    let mut bad = 0;
    for i in 0..n {
        for line in [0, 1] {
            let row: Vec<bool> = (0..n)
                .map(|j| if line == 0 { at(j, i) } else { at(i, j) })
                .collect();
            for run in row.chunk_by(|a, b| a == b) {
                if run.len() >= 5 {
                    bad += run.len() - 2;
                }
            }
            const LIKE: [bool; 11] = [
                true, false, true, true, true, false, true, false, false, false, false,
            ];
            bad += 40
                * (row.windows(11))
                    .map(|w| usize::from(w == LIKE) + usize::from(w.iter().rev().eq(LIKE.iter())))
                    .sum::<usize>();
        }
    }
    for y in 1..n {
        for x in 1..n {
            let one = at(x, y);
            if at(x - 1, y) == one && at(x, y - 1) == one && at(x - 1, y - 1) == one {
                bad += 3;
            }
        }
    }
    let dark = g.dark.iter().filter(|d| **d).count();
    bad + (dark * 100 / (n * n)).abs_diff(50) / 5 * 10
}

/// The text a phone joins a WPA network by.
fn join_text(name: &str, password: &str) -> String {
    let plain = |s: &str| {
        s.chars().fold(String::new(), |mut out, c| {
            if "\\;,\":".contains(c) {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    format!("WIFI:T:WPA;S:{};P:{};;", plain(name), plain(password))
}
fn hotspot() -> windows::core::Result<NetworkOperatorTetheringManager> {
    let profile = NetworkInformation::GetInternetConnectionProfile()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)
}
fn is_on(manager: &NetworkOperatorTetheringManager) -> bool {
    manager.TetheringOperationalState() == Ok(TetheringOperationalState::On)
}
/// This laptop's Mobile hotspot runs. Reads only that; asks Windows, so call it on a worker with
/// COM (`status::Worker`).
pub fn hotspot_on() -> bool {
    hotspot().is_ok_and(|m| is_on(&m))
}
/// The code that joins the running hotspot. Only after the owner clicked "Show code": this is
/// the one place that reads the password, and it leaves only as the finished code. On a worker,
/// as [`hotspot_on`]. None: off, or Windows did not say.
pub fn hotspot_code() -> Option<Code> {
    let manager = hotspot().ok().filter(is_on)?;
    let now = manager.GetCurrentAccessPointConfiguration().ok()?;
    let (name, password) = (now.Ssid().ok()?, now.Passphrase().ok()?);
    if name.is_empty() || password.is_empty() {
        return None;
    }
    encode(&join_text(
        &name.to_string_lossy(),
        &password.to_string_lossy(),
    ))
}

static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
/// Control Center's button: Spotlight opens on the hotspot's covered card. True if it was asked.
pub fn ask_hotspot() -> bool {
    *ASKED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    crate::preview::launch_surface("spotlight").is_ok()
}
/// Whether the hotspot's card was asked for, once, and only just after [`ask_hotspot`].
pub fn take_hotspot() -> bool {
    let asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).take();
    asked.is_some_and(|at| at.elapsed() < Duration::from_secs(5))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(g: &Code) -> Vec<String> {
        let line = |r: &[bool]| r.iter().map(|d| if *d { '#' } else { '.' }).collect();
        g.dark.chunks(g.size).map(line).collect()
    }
    /// ISO/IEC 18004: the worked example of annex I (version 1, level M, "01234567").
    #[test]
    fn check_words_of_the_standards_example() {
        let data = [
            0x10, 0x20, 0x0c, 0x56, 0x61, 0x80, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11,
            0xec, 0x11,
        ];
        assert_eq!(
            checks(&data, 10),
            [0xa5, 0x24, 0xd4, 0xc1, 0xed, 0x36, 0xc7, 0x87, 0x2c, 0x55]
        );
    }
    /// The standard's tables of format (level M) and version words.
    #[test]
    fn format_and_version_bits() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, 7].map(format_bits),
            [
                0b101010000010010,
                0b101000100100101,
                0b101111001111100,
                0b101101101001011,
                0b100010111111001,
                0b100000011001110,
                0b100111110010111,
                0b100101010100000,
            ]
        );
        assert_eq!(
            [7, 8, 9, 10].map(version_bits),
            [0x07c94, 0x085bc, 0x09a99, 0x0a4d3]
        );
    }
    #[test]
    fn size_follows_the_length_up_to_version_ten() {
        let size = |n: usize| encode(&"a".repeat(n)).map(|c| c.size);
        // The standard's byte capacities at level M.
        let room = [14, 26, 42, 62, 84, 106, 122, 152, 180, 213];
        for (version, n) in (1..).zip(room) {
            assert_eq!(size(n), Some(version * 4 + 17));
            let next = (version < 10).then_some(version * 4 + 21);
            assert_eq!(size(n + 1), next);
            assert!(fits(&"a".repeat(n)) && (fits(&"a".repeat(n + 1)) == next.is_some()));
        }
    }
    #[test]
    fn the_picture_is_whole_modules_inside_a_white_edge() {
        let code = encode("Glass").expect("short");
        let side = 464;
        let p = code.picture(side);
        assert_eq!(p.len(), (side * side * 4) as usize);
        // 21 + 8 modules of 16 px: the first finder's corner is at 64.
        let dark = |x: usize, y: usize| p[(y * side as usize + x) * 4] == 0;
        assert!(!dark(63, 64) && !dark(64, 63) && dark(64, 64) && dark(79, 79));
        assert!((0..464).all(|x| !dark(x, 0) && !dark(x, 463)));
        assert!(p.chunks(4).all(|c| c[3] == 255));
    }
    #[test]
    fn the_join_text_escapes_what_the_format_uses() {
        assert_eq!(
            join_text("My; \"Net\"", "a:b,c\\d"),
            "WIFI:T:WPA;S:My\\; \\\"Net\\\";P:a\\:b\\,c\\\\d;;"
        );
    }
    #[test]
    fn a_hotspot_ask_is_taken_once_and_not_late() {
        let ask = |at| *ASKED.lock().unwrap_or_else(PoisonError::into_inner) = at;
        ask(Some(Instant::now()));
        assert!(take_hotspot() && !take_hotspot());
        ask(Instant::now().checked_sub(Duration::from_secs(6)));
        assert!(!take_hotspot());
    }
    /// Two whole codes, worked out by a second, independent encoder that follows the same
    /// standard: version 2 (one block) and version 7 (four blocks, version bits, six squares).
    #[test]
    fn known_good_codes() {
        let small = encode("https://example.com/").expect("fits");
        assert_eq!(
            rows(&small),
            [
                "#######.#..##.###.#######",
                "#.....#..###....#.#.....#",
                "#.###.#..#....#.#.#.###.#",
                "#.###.#.###.#####.#.###.#",
                "#.###.#.#..#..###.#.###.#",
                "#.....#.##...#....#.....#",
                "#######.#.#.#.#.#.#######",
                "........##..#.#..........",
                "#...#.####.#..##.#####..#",
                "#..#.#..##.#..##.#..##.#.",
                "#..#.##.##.#####.###.##..",
                "#.#..#.#..##..##.#.#..##.",
                "###.#.#.#....##..###.####",
                "##......###.#.###...#..#.",
                "....#.##.#.#######.####..",
                "..#.#..#..##.#.#...##.##.",
                "####..#.###.##.########..",
                "........#....##.#...#....",
                "#######.#.#.....#.#.#....",
                "#.....#..#..#.#.#...####.",
                "#.###.#.####.##.#########",
                "#.###.#...#.#....###..###",
                "#.###.#..##########..#.#.",
                "#.....#....#.#....######.",
                "#######.###.##.#.##...###",
            ]
        );
        let text = "Hotspot test text that is long enough to need version seven, \
                    with its version bits and three rows of small squares.";
        let large = encode(text).expect("fits");
        assert_eq!(
            rows(&large),
            [
                "#######..#.#.........#.#.#.#.##..#..#.#######",
                "#.....#..###.#..#.#.#.#####....#.#.#..#.....#",
                "#.###.#.#.#.###....##..##..####.##.#..#.###.#",
                "#.###.#.##...#...##.###...#...#....##.#.###.#",
                "#.###.#.##..##.....#######..#.#...###.#.###.#",
                "#.....#.####....#.#.#...#.##...##.....#.....#",
                "#######.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#######",
                "........#..#...#.####...#.####..#...#........",
                "#.#####....#.####.#######....#.#.#.#..#####..",
                "#......#..##.#..#####...##.#.###...###.#.##.#",
                "#.#.######..#.##.#...#.#..#.....###.#.##.###.",
                ".#.....#########...###....#.#.#.#.#.##.####..",
                ".#.######..#.#.#.##.####.#....##..#..###....#",
                "...#...#.#.#...#...###...#...###.#.###..#..##",
                "...######..#.##..#.##..##.##.#.#.##.#.##.###.",
                ".#.....#....###.#.##.#......#####..##.#####..",
                "#.....#.##...#....#....#.##..###.###.#...#...",
                "..####..#.#.###.....##.#.....##....###.#..#.#",
                "#..#.####.##.#..###.#.###.####...##.####...#.",
                "##.###..##.###..####.#..##..#.#.##..#..######",
                "....######.####.##########....##..#.#####..#.",
                ".#..#...#.##...#....#...##.####....##...##..#",
                ".####.#.###.#....#.##.#.####.#.####.#.#.##.#.",
                "##..#...#.#..####...#...#...##..#...#...###..",
                ".#########.###..##..######.....#....######...",
                "#..#...#.######.#.#####.##.#..###..#.....#...",
                "#.##..#.#....#..###......###......#.##.....#.",
                "....##.###...##.#...#..######.#.##.##.#..####",
                "#..####...##.#..##.##...###..#.#.#...##.#....",
                ".#..##.#.#.##....#....#.##...###...####..##.#",
                "#.#.###.#.#######...##..#.#..#.#.##..#..#.#..",
                "..##.#..###.#..#.#...#..#..##...#..#.###.###.",
                "...######.######..............#.....#.#.#..#.",
                "#......#...##.#....##.##.#.####.....#....#.##",
                "....#.#..##.###..##...#...##.#.#..#.#...##.#.",
                ".####..##......##.#.#####...###.#.###.#..##..",
                "#..##.#..#...#....#.#######....#....######...",
                "........#.##..##..#.#...#....###....#...###.#",
                "#######..#.###.######.#.#.#......##.#.#.#.#..",
                "#.....#.##..#.#.#####...##.##.####.##...#####",
                "#.###.#.#.###...#...#####..#..##..#.######.#.",
                "#.###.#.#.#...#####.#.###..#.##.#....#.###.##",
                "#.###.#.##.#..####.#.#..#.#.......###..#.#.#.",
                "#.....#..#...#.#.##.##...##.#.#.#.##.#.#.##..",
                "#######.#####..###.#.#..#.#..###.###.#####.#.",
            ]
        );
    }
}
