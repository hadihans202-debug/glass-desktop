//! Unpacks raw DEFLATE (RFC 1951). The data is hostile until proven otherwise: every table, length
//! and distance is checked, nothing here can index out of range or run past the stated size.
use super::Why;

/// Where packed bytes come from and unpacked ones go. Both sides also ask for Cancel.
pub(super) trait Flow {
    /// Fills the start of `buf`; 0 = no more.
    fn more(&mut self, buf: &mut [u8]) -> Result<usize, Why>;
    fn give(&mut self, bytes: &[u8]) -> Result<(), Why>;
}

const WINDOW: usize = 1 << 15;
const MAX_BITS: usize = 15;
const LENGTHS: [(u16, u32); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Canonical Huffman code: how many codes of each length, and the symbols in code order.
struct Codes {
    count: [u16; MAX_BITS + 1],
    symbol: [u16; 288],
}
impl Codes {
    /// `None` = more codes than fit, or (unless `gaps`) fewer: not a real code.
    fn new(lengths: &[u8], gaps: bool) -> Option<Self> {
        let mut count = [0u16; MAX_BITS + 1];
        for &l in lengths {
            *count.get_mut(l as usize)? += 1;
        }
        let mut left = 1i32;
        for &n in &count[1..] {
            left = left * 2 - i32::from(n);
            if left < 0 {
                return None;
            }
        }
        // One lone code of one bit is allowed (a file with a single distance), and none at all.
        let used = lengths.len() - usize::from(count[0]);
        if left > 0 && !(gaps && (used == 0 || (used == 1 && count[1] == 1))) {
            return None;
        }
        let mut next = [0usize; MAX_BITS + 2];
        for l in 1..=MAX_BITS {
            next[l + 1] = next[l] + usize::from(count[l]);
        }
        let mut symbol = [0u16; 288];
        for (s, &l) in lengths.iter().enumerate() {
            if l > 0 {
                *symbol.get_mut(next[l as usize])? = s as u16;
                next[l as usize] += 1;
            }
        }
        count[0] = 0;
        Some(Self { count, symbol })
    }
}

struct Unpack<'a, F: Flow> {
    flow: &'a mut F,
    input: Box<[u8]>,
    at: usize,
    len: usize,
    hold: u32,
    held: u32,
    window: Box<[u8]>,
    done: u64,
    size: u64,
}
impl<F: Flow> Unpack<'_, F> {
    fn byte(&mut self) -> Result<u8, Why> {
        if self.at == self.len {
            self.len = self.flow.more(&mut self.input)?.min(self.input.len());
            self.at = 0;
            if self.len == 0 {
                return Err(Why::Damaged);
            }
        }
        self.at += 1;
        Ok(self.input[self.at - 1])
    }
    /// `n` is 16 at most.
    fn bits(&mut self, n: u32) -> Result<u32, Why> {
        while self.held < n {
            self.hold |= u32::from(self.byte()?) << self.held;
            self.held += 8;
        }
        let v = self.hold & ((1 << n) - 1);
        self.hold >>= n;
        self.held -= n;
        Ok(v)
    }
    // shortcut: one bit at a time, add a lookup table if unzipping large files feels slow.
    fn symbol(&mut self, codes: &Codes) -> Result<usize, Why> {
        let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
        for &count in &codes.count[1..] {
            code |= self.bits(1)? as usize;
            let count = usize::from(count);
            if code < first + count {
                return Ok(usize::from(codes.symbol[index + code - first]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Why::Damaged)
    }
    fn put(&mut self, b: u8) -> Result<(), Why> {
        if self.done == self.size {
            return Err(Why::Damaged);
        }
        let at = self.done as usize % WINDOW;
        self.window[at] = b;
        self.done += 1;
        if at + 1 == WINDOW {
            self.flow.give(&self.window)?;
        }
        Ok(())
    }
    fn stored(&mut self) -> Result<(), Why> {
        (self.hold, self.held) = (0, 0);
        let mut head = [0u8; 4];
        for b in &mut head {
            *b = self.byte()?;
        }
        let len = u16::from_le_bytes([head[0], head[1]]);
        if len != !u16::from_le_bytes([head[2], head[3]]) {
            return Err(Why::Damaged);
        }
        for _ in 0..len {
            let b = self.byte()?;
            self.put(b)?;
        }
        Ok(())
    }
    fn tables(&mut self) -> Result<(Codes, Codes), Why> {
        let literals = self.bits(5)? as usize + 257;
        let distances = self.bits(5)? as usize + 1;
        let used = self.bits(4)? as usize + 4;
        if literals > 286 || distances > 30 {
            return Err(Why::Damaged);
        }
        let mut lengths = [0u8; 19];
        for &i in &ORDER[..used] {
            lengths[i] = self.bits(3)? as u8;
        }
        let codes = Codes::new(&lengths, false).ok_or(Why::Damaged)?;
        let all = literals + distances;
        let mut lengths = [0u8; 316];
        let mut at = 0;
        while at < all {
            let (value, times) = match self.symbol(&codes)? {
                s @ 0..=15 => (s as u8, 1),
                16 if at == 0 => return Err(Why::Damaged),
                16 => (lengths[at - 1], 3 + self.bits(2)? as usize),
                17 => (0, 3 + self.bits(3)? as usize),
                _ => (0, 11 + self.bits(7)? as usize),
            };
            if at + times > all {
                return Err(Why::Damaged);
            }
            lengths[at..at + times].fill(value);
            at += times;
        }
        // Without an end code the block could never stop.
        if lengths[256] == 0 {
            return Err(Why::Damaged);
        }
        Codes::new(&lengths[..literals], true)
            .zip(Codes::new(&lengths[literals..all], true))
            .ok_or(Why::Damaged)
    }
    fn block(&mut self, literals: &Codes, distances: &Codes) -> Result<(), Why> {
        loop {
            let s = self.symbol(literals)?;
            match s {
                0..=255 => self.put(s as u8)?,
                256 => return Ok(()),
                _ => {
                    let &(base, extra) = LENGTHS.get(s - 257).ok_or(Why::Damaged)?;
                    let len = u32::from(base) + self.bits(extra)?;
                    let d = self.symbol(distances)? as u32;
                    let distance = match d {
                        0..=3 => d + 1,
                        4..=29 => {
                            let extra = d / 2 - 1;
                            ((2 + d % 2) << extra) + 1 + self.bits(extra)?
                        }
                        _ => return Err(Why::Damaged),
                    } as usize;
                    // Reaching back before the start would show old memory.
                    if distance as u64 > self.done {
                        return Err(Why::Damaged);
                    }
                    for _ in 0..len {
                        let from = (self.done as usize % WINDOW + WINDOW - distance) % WINDOW;
                        self.put(self.window[from])?;
                    }
                }
            }
        }
    }
}

/// Unpacks exactly `size` bytes, or fails.
pub(super) fn inflate(flow: &mut impl Flow, size: u64) -> Result<(), Why> {
    let mut u = Unpack {
        flow,
        input: vec![0; 1 << 16].into(),
        at: 0,
        len: 0,
        hold: 0,
        held: 0,
        window: vec![0; WINDOW].into(),
        done: 0,
        size,
    };
    loop {
        let last = u.bits(1)? == 1;
        match u.bits(2)? {
            0 => u.stored()?,
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                let codes = Codes::new(&l, false).zip(Codes::new(&[5; 32], false));
                let (l, d) = codes.ok_or(Why::Damaged)?;
                u.block(&l, &d)?;
            }
            2 => {
                let (l, d) = u.tables()?;
                u.block(&l, &d)?;
            }
            _ => return Err(Why::Damaged),
        }
        if last {
            break;
        }
    }
    if u.done != size {
        return Err(Why::Damaged);
    }
    let rest = u.done as usize % WINDOW;
    u.flow.give(&u.window[..rest])
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Mem<'a>(&'a [u8], Vec<u8>);
    impl Flow for Mem<'_> {
        fn more(&mut self, buf: &mut [u8]) -> Result<usize, Why> {
            // Small bites, so every refill point is hit.
            let n = self.0.len().min(7).min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
        fn give(&mut self, bytes: &[u8]) -> Result<(), Why> {
            self.1.extend(bytes);
            Ok(())
        }
    }
    fn unpack(data: &[u8], size: u64) -> Result<Vec<u8>, Why> {
        let mut m = Mem(data, Vec::new());
        inflate(&mut m, size).map(|()| m.1)
    }
    #[test]
    fn known_streams() {
        // Stored, then fixed codes (a literal; a run that overlaps itself: "a" + 9 times).
        assert_eq!(
            unpack(&[1, 3, 0, 0xfc, 0xff, 1, 2, 3], 3),
            Ok(vec![1, 2, 3])
        );
        assert_eq!(unpack(&[0x4b, 0x04, 0x00], 1), Ok(b"a".to_vec()));
        assert_eq!(
            unpack(&[0x4b, 0x4c, 0x84, 0x01, 0x00], 10),
            Ok(vec![b'a'; 10])
        );
        assert_eq!(unpack(&[3, 0], 0), Ok(vec![]));
    }
    #[test]
    fn bad_streams_are_refused() {
        for (data, size) in [
            (&[1, 3, 0, 0xfc, 0xff, 1, 2, 3][..], 2), // more than stated
            (&[1, 3, 0, 0xfc, 0xff, 1, 2, 3], 4),     // less than stated
            (&[1, 3, 0, 0xfc, 0xfe, 1, 2, 3], 3),     // length check
            (&[1, 3, 0, 0xfc], 3),                    // cut short
            (&[7, 0, 0], 0),                          // block type 3
            (&[], 0),
            (&[0x03, 0x02, 0x00], 10), // a distance before the start
        ] {
            assert_eq!(unpack(data, size), Err(Why::Damaged), "{data:?}");
        }
        assert!(Codes::new(&[1, 1, 1], true).is_none(), "too many codes");
        assert!(Codes::new(&[2, 2], true).is_none(), "too few");
        assert!(Codes::new(&[1], true).is_some() && Codes::new(&[1], false).is_none());
    }
    #[test]
    fn noise_never_panics() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..20_000 {
            let mut data = [0u8; 96];
            for b in &mut data {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *b = seed as u8;
            }
            // Every block type gets its share, most as a last block.
            data[0] = data[0] & !7 | [5, 3, 1, 4][round % 4];
            let _ = unpack(&data, 100_000);
        }
    }
}
