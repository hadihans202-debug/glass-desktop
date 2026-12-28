//! Quick Look for text and code: reads the start of one file, cuts it into rows and colours it.
//! All in memory and only while the look is open; nothing is kept or logged. Call on a worker.
use std::{io::Read, ops::Range, path::Path};
use windows::{Win32::Globalization::*, core::HSTRING};

const BYTES: usize = 256 * 1024;
const ROWS: usize = 2000;
const LETTERS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// A folder, a device, a path that is not there.
    NotAFile,
    /// A cloud file: opening it would download it.
    Online,
    NotText,
    Unreadable,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Class {
    #[default]
    Plain,
    Word,
    Quote,
    Number,
    Comment,
}
/// One row on screen.
pub struct Line {
    /// The file's line number, on the first row of a line only. None for plain text too.
    pub number: Option<u32>,
    pub text: String,
    /// Byte ranges of `text`, in order, covering all of it.
    pub runs: Vec<(Range<usize>, Class)>,
}
pub struct Text {
    /// "Rust", "Text", ...
    pub kind: &'static str,
    pub code: bool,
    pub lines: Vec<Line>,
    /// Lines of the file that were read.
    pub total: u32,
    /// There is more in the file than is shown.
    pub cut: bool,
    pub bytes: u64,
}

struct Lang {
    name: &'static str,
    ends: &'static [&'static str],
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static [u8],
    words: &'static str,
}
const C_WORDS: &str = "auto bool break case catch char class const continue default delete do double else enum extends false final float for if implements import int interface long namespace new null nullptr package private protected public return short signed sizeof static struct switch template this throw true try typedef union unsigned using var virtual void volatile while";
const JS_WORDS: &str = "async await break case catch class const continue default delete do else enum export extends false finally for from function if implements import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield";
const SHELL_WORDS: &str = "break case continue do done echo elif else esac exit export fi for function if in local param return set then until while";
#[rustfmt::skip]
const LANGS: &[Lang] = &[
    Lang { name: "Rust", ends: &["rs"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"", words: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while" },
    Lang { name: "Python", ends: &["py", "pyw"], line: &["#"], block: None, quotes: b"\"'", words: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield" },
    Lang { name: "JavaScript", ends: &["js", "mjs", "cjs", "jsx"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'`", words: JS_WORDS },
    Lang { name: "TypeScript", ends: &["ts", "tsx"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'`", words: JS_WORDS },
    Lang { name: "C#", ends: &["cs"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'", words: C_WORDS },
    Lang { name: "C", ends: &["c", "h"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'", words: C_WORDS },
    Lang { name: "C++", ends: &["cpp", "cc", "cxx", "hpp", "hh"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'", words: C_WORDS },
    Lang { name: "Java", ends: &["java", "kt", "kts"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'", words: C_WORDS },
    Lang { name: "Go", ends: &["go"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'`", words: "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var" },
    Lang { name: "Swift", ends: &["swift", "dart", "php"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"'", words: C_WORDS },
    Lang { name: "PowerShell", ends: &["ps1", "psm1", "psd1"], line: &["#"], block: Some(("<#", "#>")), quotes: b"\"'", words: SHELL_WORDS },
    Lang { name: "Shell", ends: &["sh", "bash", "zsh"], line: &["#"], block: None, quotes: b"\"'", words: SHELL_WORDS },
    Lang { name: "Batch", ends: &["bat", "cmd"], line: &["::", "rem ", "REM "], block: None, quotes: b"\"", words: "call echo else exit for goto if in not set" },
    Lang { name: "TOML", ends: &["toml"], line: &["#"], block: None, quotes: b"\"'", words: "true false" },
    Lang { name: "YAML", ends: &["yaml", "yml"], line: &["#"], block: None, quotes: b"\"'", words: "true false null" },
    Lang { name: "Settings", ends: &["ini", "cfg", "conf", "properties", "gitignore", "gitattributes", "editorconfig", "env"], line: &["#", ";"], block: None, quotes: b"\"", words: "" },
    Lang { name: "JSON", ends: &["json", "jsonc"], line: &["//"], block: Some(("/*", "*/")), quotes: b"\"", words: "true false null" },
    Lang { name: "SQL", ends: &["sql"], line: &["--"], block: Some(("/*", "*/")), quotes: b"'\"", words: "select from where insert into values update set delete create table drop alter join left right inner outer on group by order having limit and or not null as distinct union SELECT FROM WHERE INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE DROP ALTER JOIN LEFT RIGHT INNER OUTER ON GROUP BY ORDER HAVING LIMIT AND OR NOT NULL AS DISTINCT UNION" },
    Lang { name: "XML", ends: &["xml", "html", "htm", "svg", "xaml", "csproj"], line: &[], block: Some(("<!--", "-->")), quotes: b"\"", words: "" },
    Lang { name: "CSS", ends: &["css", "scss", "less"], line: &[], block: Some(("/*", "*/")), quotes: b"\"'", words: "" },
    Lang { name: "Lua", ends: &["lua"], line: &["--"], block: None, quotes: b"\"'", words: "and break do else elseif end false for function if in local nil not or repeat return then true until while" },
];
/// Plain text: shown without numbers or colours.
const PLAIN: &[(&str, &str)] = &[
    ("txt", "Text"),
    ("md", "Markdown"),
    ("markdown", "Markdown"),
    ("log", "Log"),
    ("csv", "CSV"),
    ("tsv", "TSV"),
    ("srt", "Subtitles"),
    ("vtt", "Subtitles"),
];

/// The name's ending in small letters; for ".gitignore" and the like the whole name.
fn ending(path: &Path) -> String {
    let end = path.extension().or_else(|| path.file_name());
    end.and_then(|e| e.to_str())
        .unwrap_or_default()
        .trim_start_matches('.')
        .to_ascii_lowercase()
}
fn lang(end: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|l| l.ends.contains(&end))
}
/// A text or code file by its name. Others are only sniffed by [`read`] after Space.
pub fn known(path: &Path) -> bool {
    let end = ending(path);
    lang(&end).is_some() || PLAIN.iter().any(|p| p.0 == end)
}
/// Whether `.ts` here is a video stream (packets of 188 bytes, each starting 0x47), not code.
pub fn video_stream(head: &[u8]) -> bool {
    head.first() == Some(&0x47) && head.get(188).is_none_or(|&b| b == 0x47)
}

/// Reads at most 256 KB of `path` and cuts it into rows of at most `columns` letters.
pub fn read(path: &Path, columns: usize) -> Result<Text, Why> {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\.\") || !path.is_absolute() {
        return Err(Why::NotAFile);
    }
    if crate::pilot_data::offline(&HSTRING::from(path)) {
        // (a path that is not there reads as all bits set)
        return Err(if path.exists() {
            Why::Online
        } else {
            Why::NotAFile
        });
    }
    let meta = std::fs::metadata(path).map_err(|_| Why::NotAFile)?;
    if !meta.is_file() {
        return Err(Why::NotAFile);
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(BYTES as u64).read_to_end(&mut data))
        .map_err(|_| Why::Unreadable)?;
    let end = ending(path);
    if end == "ts" && video_stream(&data) {
        return Err(Why::NotText);
    }
    let more = meta.len() > data.len() as u64;
    let all = decode(&data, more).ok_or(Why::NotText)?;
    let mut out = lay_out(&all, &end, columns);
    out.cut |= more;
    out.bytes = meta.len();
    Ok(out)
}

/// UTF-8 with or without mark, UTF-16 with mark, else the PC's own code page. None: not text.
fn decode(data: &[u8], cut: bool) -> Option<String> {
    let wide = |rest: &[u8], big: bool| {
        let units = rest.as_chunks::<2>().0.iter().map(|c| {
            let c = [c[0], c[1]];
            if big {
                u16::from_be_bytes(c)
            } else {
                u16::from_le_bytes(c)
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{fffd}'))
            .collect()
    };
    match data {
        [0xff, 0xfe, rest @ ..] => return Some(wide(rest, false)),
        [0xfe, 0xff, rest @ ..] => return Some(wide(rest, true)),
        _ => {}
    }
    let data = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data);
    if data[..data.len().min(4096)].contains(&0) {
        return None;
    }
    match std::str::from_utf8(data) {
        Ok(s) => Some(s.to_owned()),
        // Our own limit cut a letter in half.
        Err(e) if cut && e.error_len().is_none() => {
            Some(String::from_utf8_lossy(&data[..e.valid_up_to()]).into_owned())
        }
        Err(_) => code_page(data),
    }
}
fn code_page(data: &[u8]) -> Option<String> {
    if data.is_empty() {
        return Some(String::new());
    }
    // SAFETY: the first call measures, the second writes into a buffer of that size.
    unsafe {
        let n = MultiByteToWideChar(CP_ACP, Default::default(), data, None);
        let mut out = vec![0u16; usize::try_from(n).ok().filter(|&n| n > 0)?];
        let n = MultiByteToWideChar(CP_ACP, Default::default(), data, Some(&mut out));
        Some(String::from_utf16_lossy(&out[..usize::try_from(n).ok()?]))
    }
}

/// How many columns a letter takes in the fixed-width font.
pub fn wide(c: char) -> usize {
    match c as u32 {
        0x300..=0x36f | 0x200b..=0x200d | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f
        | 0x2e80..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x1f300..=0x1faff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}
/// Tabs to the next fourth column, then control and direction-changing letters as a dot, so a
/// file cannot hide what it says.
fn clean(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for c in line.chars().take(LETTERS) {
        match c {
            '\t' => {
                let n = 4 - column % 4;
                out.extend(std::iter::repeat_n(' ', n));
                column += n;
            }
            c => {
                let hidden = c.is_control()
                    || matches!(c as u32, 0x200e | 0x200f | 0x202a..=0x202e | 0x2066..=0x2069);
                let c = if hidden { '•' } else { c };
                out.push(c);
                column += wide(c);
            }
        }
    }
    out
}

/// One line's colours. `inside` says whether a block comment is open, before and after.
fn colours(line: &str, lang: &Lang, inside: &mut bool) -> Vec<(Range<usize>, Class)> {
    let b = line.as_bytes();
    let mut runs: Vec<(Range<usize>, Class)> = Vec::new();
    let mut put = |from: usize, to: usize, class: Class| match runs.last_mut() {
        _ if from >= to => {}
        Some(last) if last.1 == class => last.0.end = to,
        _ => runs.push((from..to, class)),
    };
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let mut i = 0;
    while i < b.len() {
        let rest = &line[i..];
        if let Some((open, close)) = lang.block
            && (*inside || rest.starts_with(open))
        {
            let skip = if *inside { 0 } else { open.len() };
            let end = rest[skip..].find(close).map(|n| i + skip + n + close.len());
            *inside = end.is_none();
            let end = end.unwrap_or(b.len());
            put(i, end, Class::Comment);
            i = end;
            continue;
        }
        if lang.line.iter().any(|m| rest.starts_with(m)) {
            put(i, b.len(), Class::Comment);
            break;
        }
        let c = b[i];
        if lang.quotes.contains(&c) {
            let mut j = i + 1;
            while j < b.len() && b[j] != c {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            // An escape may have stepped into a letter of several bytes.
            let mut j = (j + 1).min(b.len());
            while !line.is_char_boundary(j) {
                j += 1;
            }
            put(i, j, Class::Quote);
            i = j;
            continue;
        }
        let mut j = i;
        while j < b.len() && word(b[j]) {
            j += 1;
        }
        if j == i {
            // Punctuation is one byte: letters of several bytes are `word`.
            put(i, i + 1, Class::Plain);
            i += 1;
            continue;
        }
        let class = if c.is_ascii_digit() {
            Class::Number
        } else if lang.words.split(' ').any(|w| w == &line[i..j]) {
            Class::Word
        } else {
            Class::Plain
        };
        put(i, j, class);
        i = j;
    }
    runs
}

/// Where the rows of a line start: at most `columns` wide, broken at any letter.
fn cuts(line: &str, columns: usize) -> Vec<usize> {
    let (mut cuts, mut at) = (vec![0], 0);
    for (i, c) in line.char_indices() {
        let w = wide(c);
        if at + w > columns && at > 0 {
            cuts.push(i);
            at = 0;
        }
        at += w;
    }
    cuts
}
fn lay_out(all: &str, end: &str, columns: usize) -> Text {
    let columns = columns.max(8);
    let lang = lang(end);
    let kind = lang
        .map(|l| l.name)
        .or_else(|| PLAIN.iter().find(|p| p.0 == end).map(|p| p.1))
        .unwrap_or("Text");
    let mut out = Text {
        kind,
        code: lang.is_some(),
        lines: Vec::new(),
        total: 0,
        cut: false,
        bytes: 0,
    };
    let mut inside = false;
    for raw in all.lines() {
        if out.lines.len() >= ROWS {
            out.cut = true;
            break;
        }
        out.total += 1;
        out.cut |= raw.chars().nth(LETTERS).is_some();
        let line = clean(raw);
        let runs = match lang {
            Some(l) => colours(&line, l, &mut inside),
            None => (!line.is_empty())
                .then_some((0..line.len(), Class::Plain))
                .into_iter()
                .collect(),
        };
        let cuts = cuts(&line, columns);
        for (n, &from) in cuts.iter().enumerate() {
            if out.lines.len() >= ROWS {
                out.cut = true;
                break;
            }
            let to = cuts.get(n + 1).copied().unwrap_or(line.len());
            out.lines.push(Line {
                number: (n == 0 && out.code).then_some(out.total),
                text: line[from..to].to_owned(),
                runs: runs
                    .iter()
                    .filter(|r| r.0.start < to && r.0.end > from)
                    .map(|r| (r.0.start.max(from) - from..r.0.end.min(to) - from, r.1))
                    .collect(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(t: &Text) -> Vec<&str> {
        t.lines.iter().map(|l| l.text.as_str()).collect()
    }
    fn classes(line: &str, end: &str, inside: &mut bool) -> Vec<(String, Class)> {
        let runs = colours(line, lang(end).expect("a language"), inside);
        // They cover the line, in order, without overlap.
        let mut at = 0;
        for r in &runs {
            assert_eq!(r.0.start, at);
            at = r.0.end;
        }
        assert_eq!(at, line.len());
        runs.into_iter()
            .map(|r| (line[r.0].to_owned(), r.1))
            .filter(|r| r.1 != Class::Plain)
            .collect()
    }

    #[test]
    fn every_way_of_writing_a_file_is_read() {
        let text = "héllo\r\nworld";
        for data in [
            text.as_bytes().to_vec(),
            [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
            [0xfeffu16]
                .into_iter()
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect(),
            [0xfeffu16]
                .into_iter()
                .chain(text.encode_utf16())
                .flat_map(u16::to_be_bytes)
                .collect(),
        ] {
            assert_eq!(decode(&data, false).as_deref(), Some(text));
        }
        assert_eq!(decode(b"", false).as_deref(), Some(""));
        assert_eq!(rows(&lay_out("\n\n", "txt", 80)), ["", ""]);
        assert_eq!(rows(&lay_out("a\r\nb\nc", "txt", 80)), ["a", "b", "c"]);
        // Broken UTF-8 goes by the PC's code page; a zero byte is no text.
        assert!(decode(b"a\xff\xfdb\xc3", false).is_some());
        assert_eq!(decode(b"ab\0c", false), None);
        // A letter cut by the read limit does not turn the whole file into another code page.
        assert_eq!(decode(b"h\xc3\xa9\xc3", true).as_deref(), Some("hé"));
    }
    #[test]
    fn tabs_long_lines_and_hidden_letters() {
        let t = lay_out("a\tbc\tx\u{202e}\u{7}\n", "rs", 80);
        assert_eq!(rows(&t), ["a   bc  x••"]);
        let t = lay_out(&format!("{}\nshort", "x".repeat(1000)), "rs", 90);
        assert_eq!(t.lines.len(), 13);
        assert!(t.lines[..12].iter().all(|l| l.text.len() <= 90));
        assert_eq!(t.lines[0].number, Some(1));
        assert_eq!(t.lines[1].number, None);
        assert_eq!(t.lines[12].number, Some(2));
        assert!(!t.cut);
        assert!(lay_out(&"x".repeat(1001), "rs", 90).cut);
        // Letters of double width take two columns.
        assert_eq!(
            rows(&lay_out("漢字漢字漢字", "txt", 8)),
            ["漢字漢字", "漢字"]
        );
        let long = lay_out(&"a\n".repeat(5000), "txt", 80);
        assert_eq!((long.lines.len(), long.total, long.cut), (2000, 2000, true));
    }
    #[test]
    fn colours_keep_comments_and_quotes_apart() {
        use Class::*;
        let mut inside = false;
        let s = |v: &[(&str, Class)]| {
            v.iter()
                .map(|(a, c)| ((*a).to_owned(), *c))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            classes("let a = \"// no\"; // \"yes\" 4", "rs", &mut inside),
            s(&[
                ("let", Word),
                ("\"// no\"", Quote),
                ("// \"yes\" 4", Comment)
            ])
        );
        assert_eq!(
            classes("x = 4 /* one", "rs", &mut inside),
            s(&[("4", Number), ("/* one", Comment)])
        );
        assert!(inside);
        assert_eq!(classes("two", "rs", &mut inside), s(&[("two", Comment)]));
        assert_eq!(
            classes("three */ fn", "rs", &mut inside),
            s(&[("three */", Comment), ("fn", Word)])
        );
        assert!(!inside);
        assert_eq!(
            classes("s = \"open \\é", "py", &mut inside),
            s(&[("\"open \\é", Quote)])
        );
        assert_eq!(
            classes("é = 'a\\", "py", &mut inside),
            s(&[("'a\\", Quote)])
        );
    }
    #[test]
    fn which_files_are_text() {
        for name in ["a.rs", "A.TXT", ".gitignore", "x.ts", "b.ps1"] {
            assert!(known(Path::new(name)), "{name}");
        }
        for name in ["a.mts", "a.exe", "a", "a.png"] {
            assert!(!known(Path::new(name)), "{name}");
        }
        let mut stream = vec![0x47u8; 400];
        assert!(video_stream(&stream));
        stream[188] = b' ';
        assert!(!video_stream(&stream) && !video_stream(b"import x"));
    }
    #[test]
    fn reads_real_files_and_refuses_the_rest() {
        let dir = std::env::temp_dir().join(format!("glass-textlook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let put = |name: &str, data: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, data).expect("a scratch file");
            path
        };
        let Ok(t) = read(&put("a.rs", b"fn main() {}\n"), 80) else {
            panic!("read");
        };
        assert_eq!((t.kind, t.code, t.total, t.bytes), ("Rust", true, 1, 13));
        let why = |p: &Path| read(p, 80).err();
        assert_eq!(why(&put("z.bin", b"ab\0\0")), Some(Why::NotText));
        assert_eq!(why(&put("v.ts", &[0x47; 376])), Some(Why::NotText));
        assert_eq!(why(&dir), Some(Why::NotAFile));
        assert_eq!(why(&dir.join("gone.txt")), Some(Why::NotAFile));
        assert_eq!(why(Path::new(r"\\.\pipe\x")), Some(Why::NotAFile));
        let big = put("big.log", &b"0123456789\n".repeat(30_000));
        assert!(read(&big, 80).is_ok_and(|t| t.cut));
        std::fs::remove_dir_all(dir).expect("own scratch folder");
    }
}
