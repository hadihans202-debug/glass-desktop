//! A small PDF writer: one JPEG per page, with invisible words over it if there are any. Writes
//! straight through, so only one page is ever in memory. No title, date or author goes in.
use std::io::{Error, Result, Write};

/// No side of a page may be longer (points).
const LONGEST: f32 = 14_400.;
/// Windows-1252 from 0x80 on; a control character marks an unused place.
const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";

/// A word and its box in the picture's own pixels, from the top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
/// The word as a PDF string; `None` when a letter has no place in the reader's own Western font
/// (never a "?" instead).
fn literal(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let byte = match c {
            _ if c.is_control() => return None,
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
            _ => 0x80 + HIGH.chars().position(|h| h == c)? as u8,
        };
        if matches!(byte, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(byte);
    }
    (!out.is_empty()).then_some(out)
}

/// Object 1 is the catalog, 2 the page tree, 3 the font; then three objects for every page.
pub struct Writer<W> {
    to: W,
    at: u64,
    /// Where object n + 1 starts.
    objects: Vec<u64>,
    words: bool,
}
impl<W: Write> Writer<W> {
    pub fn new(to: W) -> Result<Self> {
        let mut w = Self {
            to,
            at: 0,
            objects: vec![0; 3],
            words: false,
        };
        // Four high bytes: "this is not text" for old mail programs.
        w.put(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
        Ok(w)
    }
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.to.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }
    /// Bytes so far.
    pub fn len(&self) -> u64 {
        self.at
    }
    fn object(&mut self, n: usize, dict: &str, stream: Option<&[u8]>) -> Result<()> {
        self.objects[n - 1] = self.at;
        self.put(format!("{n} 0 obj\n<< {dict} >>\n").as_bytes())?;
        if let Some(bytes) = stream {
            self.put(b"stream\n")?;
            self.put(bytes)?;
            self.put(b"\nendstream\n")?;
        }
        self.put(b"endobj\n")
    }
    /// One page of `size` points (made smaller if a side is over the limit) filled by `jpeg` of
    /// `pixels`. Gives how many of the `words` could be written.
    pub fn page(
        &mut self,
        jpeg: &[u8],
        pixels: (u32, u32),
        size: (f32, f32),
        words: &[Word],
    ) -> Result<usize> {
        let shrink = (LONGEST / size.0.max(size.1)).min(1.);
        let (width, height) = (size.0 * shrink, size.1 * shrink);
        let (across, down) = (width / pixels.0 as f32, height / pixels.1 as f32);
        let mut draw = format!("q {width:.2} 0 0 {height:.2} 0 0 cm /I Do Q\n").into_bytes();
        let mut written = 0;
        for w in words {
            let size = w.height * down;
            let Some(text) = literal(&w.text).filter(|_| size > 0. && w.width > 0.) else {
                continue;
            };
            draw.extend(if written == 0 { &b"BT 3 Tr\n"[..] } else { b"" });
            written += 1;
            // Every Courier letter is 0.6 of its size wide: stretched to fill the box.
            let stretch = 100. * w.width * across / (0.6 * size * w.text.chars().count() as f32);
            let (x, y) = (w.x * across, height - (w.y + w.height) * down);
            draw.extend(
                format!("/F {size:.2} Tf {stretch:.2} Tz 1 0 0 1 {x:.2} {y:.2} Tm (").bytes(),
            );
            draw.extend(text);
            // The space keeps copied words apart.
            draw.extend(b" ) Tj\n");
        }
        if written > 0 {
            draw.extend(b"ET\n");
            self.words = true;
        }
        let n = self.objects.len() + 1;
        self.objects.extend([0; 3]);
        self.object(
            n,
            &format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /DCTDecode /Length {}",
                pixels.0,
                pixels.1,
                jpeg.len()
            ),
            Some(jpeg),
        )?;
        self.object(n + 1, &format!("/Length {}", draw.len()), Some(&draw))?;
        let font = if written > 0 {
            "/Font << /F 3 0 R >> "
        } else {
            ""
        };
        self.object(
            n + 2,
            &format!(
                "/Type /Page /Parent 2 0 R /Rotate 0 /MediaBox [0 0 {width:.2} {height:.2}] \
                 /Resources << {font}/XObject << /I {n} 0 R >> >> /Contents {} 0 R",
                n + 1
            ),
            None,
        )?;
        Ok(written)
    }
    pub fn finish(mut self) -> Result<()> {
        let pages: Vec<_> = (6..=self.objects.len()).step_by(3).collect();
        let kids: String = pages.iter().map(|n| format!("{n} 0 R ")).collect();
        self.object(1, "/Type /Catalog /Pages 2 0 R", None)?;
        self.object(
            2,
            &format!("/Type /Pages /Count {} /Kids [{kids}]", pages.len()),
            None,
        )?;
        // One of the fonts every reader brings along; without words it is an unused empty object.
        let font = if self.words {
            "/Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding"
        } else {
            ""
        };
        self.object(3, font, None)?;
        let start = self.at;
        if start > 9_999_999_999 {
            return Err(Error::other("over 10 digits"));
        }
        let count = self.objects.len() + 1;
        let mut table = format!("xref\n0 {count}\n0000000000 65535 f \n");
        table.extend(self.objects.iter().map(|at| format!("{at:010} 00000 n \n")));
        table += &format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n");
        self.put(table.as_bytes())?;
        self.to.flush()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub fn find(all: &[u8], what: &[u8]) -> Option<usize> {
        all.windows(what.len()).position(|w| w == what)
    }
    fn count(all: &[u8], what: &[u8]) -> usize {
        all.windows(what.len()).filter(|w| *w == what).count()
    }
    /// Every table entry points at its object; gives the number of pages.
    pub fn check(pdf: &[u8]) -> usize {
        assert!(pdf.starts_with(b"%PDF-1.4\n") && pdf.ends_with(b"%%EOF\n"));
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 40..]).into_owned();
        let start: usize = tail
            .lines()
            .rev()
            .nth(1)
            .and_then(|n| n.parse().ok())
            .expect("startxref");
        let table = &pdf[start..];
        assert!(table.starts_with(b"xref\n0 "));
        let head = find(table, b"0000000000 65535 f \n").expect("first entry");
        let entries: Vec<_> = table[head + 20..]
            .chunks(20)
            .take_while(|e| e.ends_with(b" 00000 n \n"))
            .collect();
        for (i, e) in entries.iter().enumerate() {
            let at: usize = String::from_utf8_lossy(&e[..10]).parse().expect("offset");
            assert!(pdf[at..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()));
        }
        let pages = count(pdf, b"/Type /Page /");
        assert!(find(pdf, format!("/Count {pages} ").as_bytes()).is_some());
        assert_eq!(entries.len(), 3 + pages * 3);
        pages
    }
    fn word(text: &str) -> Word {
        Word {
            text: text.into(),
            x: 10.,
            y: 20.,
            width: 60.,
            height: 10.,
        }
    }

    #[test]
    fn the_table_points_at_every_object() {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out).expect("start");
        for i in 1..=12 {
            w.page(&vec![7; i * 100], (100, 200), (595., 1190.), &[])
                .expect("page");
        }
        let before = w.len();
        w.finish().expect("finish");
        assert!(before < out.len() as u64);
        assert_eq!(check(&out), 12);
        for never in [&b"/Info"[..], b"Courier", b"/Font", b"Tr"] {
            assert!(find(&out, never).is_none());
        }
    }
    #[test]
    fn a_very_long_page_is_made_to_fit() {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out).expect("start");
        w.page(b"x", (10, 1000), (595., 59_500.), &[])
            .expect("page");
        w.finish().expect("finish");
        assert!(find(&out, b"/MediaBox [0 0 144.00 14400.00]").is_some());
    }
    #[test]
    fn words_are_invisible_and_sit_on_their_box() {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out).expect("start");
        let words = ["Hi(5)\\", "café", "سلام", "“€”"].map(word);
        // Half a point per pixel.
        let n = w.page(b"x", (200, 400), (100., 200.), &words);
        assert_eq!(n.expect("page"), 3, "Arabic is left out whole");
        w.finish().expect("finish");
        check(&out);
        // 60 px = 30 pt over 4 letters of 0.6 x 5 pt: 250 %. Bottom at 200 - 30 / 2 = 185.
        let line = b"/F 5.00 Tf 250.00 Tz 1 0 0 1 5.00 185.00 Tm (caf\xe9 ) Tj";
        assert!(find(&out, line).is_some());
        assert!(find(&out, b"(Hi\\(5\\)\\\\ ) Tj").is_some());
        assert!(find(&out, b"(\x93\x80\x94 ) Tj").is_some());
        assert_eq!(count(&out, b"BT 3 Tr\n"), 1);
        assert_eq!((count(&out, b"\nET\n"), count(&out, b"/Courier")), (1, 1));
        assert_eq!(literal("a\u{81}"), None);
        assert_eq!(literal(""), None);
    }
}
