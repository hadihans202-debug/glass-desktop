#![forbid(unsafe_code)]
//! Provider adapters return data only. No user script runs inside the shell.
pub mod online;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Owner,
    Local,
    Lrclib,
    Plain,
}
pub struct Line {
    starts: std::sync::Arc<[(i64, usize)]>,
    pub ms: i64,
    pub text: String,
}
pub struct Track {
    pub source: Source,
    pub lines: Vec<Line>,
    pub offset_ms: i64,
}
fn stamp(tag: &str) -> Option<i64> {
    let (m, s) = tag.split_once(':')?;
    let (s, f) = s.split_once(['.', ':']).unwrap_or((s, ""));
    if ![m, s, f]
        .iter()
        .all(|v| v.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (m, s) = (m.parse::<u32>().ok()?, s.parse::<u32>().ok()?);
    if s >= 60 {
        return None;
    }
    let f = &f[..f.len().min(3)];
    let fraction = f.parse::<u32>().unwrap_or(0) * 10u32.pow(3 - f.len() as u32);
    Some(m as i64 * 60000 + s as i64 * 1000 + fraction as i64)
}
impl Track {
    pub fn parse(source: Source, data: &str) -> Option<Self> {
        if data.len() > 1_048_576 {
            return None;
        }
        let mut lines = vec![];
        let mut offset_ms = 0;
        let mut decoded = 0usize;
        for raw in data.trim_start_matches('\u{feff}').lines() {
            let mut text = raw.trim();
            let mut times = vec![];
            while let Some((tag, rest)) = text.strip_prefix('[').and_then(|x| x.split_once(']')) {
                if let Some(value) = tag
                    .split_once(':')
                    .filter(|(name, _)| name.eq_ignore_ascii_case("offset"))
                    .map(|(_, v)| v)
                    .and_then(|v| v.trim().parse::<i32>().ok())
                {
                    offset_ms = i64::from(value)
                } else if let Some(t) = stamp(tag) {
                    times.push(t)
                } else {
                    break;
                }
                text = rest.trim_start();
            }
            let (text, starts) = words(text, times.first().copied().unwrap_or(0));
            let starts: std::sync::Arc<[_]> = starts.into();
            for ms in times {
                decoded += text.len();
                if decoded > 2_097_152 || lines.len() >= 65536 {
                    return None;
                }
                lines.push(Line {
                    ms,
                    text: text.clone(),
                    starts: starts.clone(),
                });
            }
        }
        lines.sort_by_key(|line| line.ms);
        (!lines.is_empty()).then_some(Self {
            source,
            lines,
            offset_ms,
        })
    }
    pub fn plain(data: &str, duration_ms: i64) -> Option<Self> {
        if data.len() > 1_048_576 {
            return None;
        }
        let clean = data
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let count = clean.clone().count();
        if count == 0 || count > 65536 {
            return None;
        }
        let span = if duration_ms > 0 {
            duration_ms
        } else {
            count as i64 * 4000
        };
        let lines = clean
            .enumerate()
            .map(|(i, text)| Line {
                ms: (span as i128 * i as i128 / count as i128) as i64,
                text: text.into(),
                starts: Default::default(),
            })
            .collect();
        Some(Self {
            source: Source::Plain,
            lines,
            offset_ms: 0,
        })
    }
    /// Return the sung and upcoming spans on UTF-8 boundaries, including after seeks.
    /// Keep timed word boundaries even when conversion changes UTF-8 byte lengths.
    pub fn map_script(&self, mut convert: impl FnMut(&str) -> Option<String>) -> Option<Self> {
        let mut lines = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            let mut text = String::new();
            let mut starts = Vec::with_capacity(line.starts.len());
            let mut pos = 0;
            for &(time, end) in line.starts.iter() {
                text.push_str(&convert(line.text.get(pos..end)?)?);
                starts.push((time, text.len()));
                pos = end;
            }
            text.push_str(&convert(line.text.get(pos..)?)?);
            lines.push(Line {
                starts: starts.into(),
                text,
                ms: line.ms,
            });
        }
        Some(Self {
            lines,
            source: self.source,
            offset_ms: self.offset_ms,
        })
    }
    pub fn highlight(
        &self,
        position_ms: i64,
        adjust_ms: i64,
        duration_ms: i64,
    ) -> Option<(&str, &str)> {
        let i = self.active(position_ms, adjust_ms)?;
        let line = &self.lines[i];
        let elapsed = position_ms
            .saturating_add(self.offset_ms)
            .saturating_add(adjust_ms)
            .saturating_sub(line.ms);
        let split = if line.starts.is_empty() {
            let span = self
                .lines
                .get(i + 1)
                .map_or(duration_ms, |l| l.ms)
                .saturating_sub(line.ms);
            let span = if span > 0 { span } else { 4000 };
            let n = line.text.split_whitespace().count();
            let words = (elapsed as u128 * n as u128 / span as u128).min(n as u128) as usize;
            line.text
                .split_whitespace()
                .nth(words.saturating_add(1))
                .map_or(line.text.len(), |next| {
                    next.as_ptr() as usize - line.text.as_ptr() as usize
                })
        } else {
            let index = line.starts.partition_point(|&(ms, _)| ms <= elapsed);
            line.starts
                .get(index)
                .map_or(line.text.len(), |&(_, pos)| pos)
        };
        Some(line.text.split_at(split))
    }
    pub fn active(&self, position_ms: i64, adjust_ms: i64) -> Option<usize> {
        let t = position_ms
            .saturating_add(self.offset_ms)
            .saturating_add(adjust_ms);
        self.lines
            .partition_point(|line| line.ms <= t)
            .checked_sub(1)
    }
}
/// Call with owner, local and network results in the user's preferred order.
pub fn choose<'a>(sources: impl IntoIterator<Item = (Source, &'a str)>) -> Option<Track> {
    sources
        .into_iter()
        .find_map(|(s, data)| Track::parse(s, data))
}
#[test]
fn timing() {
    let t = choose([
        (Source::Owner, "[00:60]x"),
        (
            Source::Local,
            "[offset:+20]\n[00:03][00:01.20]A\n[00:02.001]B",
        ),
    ])
    .expect("track");
    assert_eq!(t.active(1179, 0), None);
    assert_eq!(t.active(1180, 0), Some(0));
    assert_eq!(t.active(1981, 0), Some(1));
    assert_eq!(t.active(2980, 0), Some(2));
    assert_eq!(t.active(3000, -1500), Some(0));
    assert_eq!(stamp("1:02.1111"), Some(62111));
}
pub enum ScriptOutput {
    Timed(Track),
    Plain(String),
}
/// Consume the result from the owner's separate provider. Failed or late results
/// fall through to the next source. Metadata and output never go into diagnostics.
pub fn script_output(exit: i32, elapsed_ms: u64, stdout: &str) -> Option<ScriptOutput> {
    if exit != 0 || elapsed_ms > 8000 || stdout.len() > 1_048_576 || stdout.trim().is_empty() {
        return None;
    }
    if let Some(track) = Track::parse(Source::Owner, stdout) {
        return Some(ScriptOutput::Timed(track));
    }
    Some(ScriptOutput::Plain(stdout.trim().to_owned()))
}
#[test]
fn timeout() {
    assert!(script_output(0, 8001, "text").is_none());
    assert!(script_output(1, 0, "text").is_none());
    assert!(matches!(
        script_output(0, 8000, "text"),
        Some(ScriptOutput::Plain(_))
    ));
}

/// A provider receives borrowed metadata only while resolving a request.
pub struct Song<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub album: &'a str,
    pub seconds: u32,
}
pub trait Provider {
    fn resolve(&mut self, source: Source, song: &Song<'_>) -> Option<ScriptOutput>;
}
/// Preserve the first plain result while looking for synchronized lines.
pub fn fetch(
    provider: &mut impl Provider,
    order: &[Source],
    song: &Song<'_>,
) -> Option<ScriptOutput> {
    let mut fallback = None;
    for &source in order {
        let request = Song {
            album: if source == Source::Owner {
                song.album
            } else {
                ""
            },
            ..*song
        };
        match provider.resolve(source, &request) {
            Some(timed @ ScriptOutput::Timed(_)) => return Some(timed),
            Some(plain @ ScriptOutput::Plain(_)) if fallback.is_none() => fallback = Some(plain),
            _ => {}
        }
    }
    fallback
}
#[test]
fn prefer_timed() {
    struct Fixture;
    impl Provider for Fixture {
        fn resolve(&mut self, source: Source, _: &Song<'_>) -> Option<ScriptOutput> {
            if source == Source::Local {
                script_output(0, 1, "plain")
            } else {
                script_output(0, 1, "[00:01]timed")
            }
        }
    }
    let song = Song {
        artist: "",
        title: "",
        album: "",
        seconds: 5,
    };
    assert!(matches!(
        fetch(&mut Fixture, &[Source::Local, Source::Owner], &song),
        Some(ScriptOutput::Timed(_))
    ));
}

fn words(mut input: &str, origin: i64) -> (String, Vec<(i64, usize)>) {
    let mut starts = Vec::new();
    let mut out = String::with_capacity(input.len());
    while let Some((prefix, tail)) = input.split_once('<') {
        out.push_str(prefix);
        if let Some(end) = tail.as_bytes().iter().take(16).position(|&b| b == b'>')
            && let Some(ms) = stamp(&tail[..end])
        {
            starts.push((ms - origin, out.len()));
            input = &tail[end + 1..];
        } else {
            out.push('<');
            input = tail;
        }
    }
    out.push_str(input);
    let leading = out.len() - out.trim_start().len();
    let text = out.trim();
    for (_, pos) in &mut starts {
        *pos = pos.saturating_sub(leading).min(text.len());
    }
    if !starts.is_sorted_by_key(|p| p.0) {
        starts.clear();
    }
    (text.to_owned(), starts)
}
#[test]
fn chorus() {
    let data = format!(
        "[offset: -500]\n{}<00:07.50>one <00:07.8>two <keep>",
        "[00:07:50]".repeat(65)
    );
    let t = Track::parse(Source::Local, &data).expect("timed");
    assert_eq!(t.lines.len(), 65);
    assert_eq!(t.offset_ms, -500);
    assert_eq!(t.lines[0].ms, 7500);
    assert_eq!(t.lines[0].text, "one two <keep>");
}

#[test]
fn private_album() {
    struct Check;
    impl Provider for Check {
        fn resolve(&mut self, source: Source, song: &Song<'_>) -> Option<ScriptOutput> {
            assert_eq!(
                song.album,
                if source == Source::Owner {
                    "example"
                } else {
                    ""
                }
            );
            None
        }
    }
    let _ = fetch(
        &mut Check,
        &[Source::Local, Source::Lrclib, Source::Plain, Source::Owner],
        &Song {
            artist: "",
            title: "",
            album: "example",
            seconds: 0,
        },
    );
}

#[test]
fn mixed_case_offset_and_word_edges() {
    let t = Track::parse(
        Source::Local,
        "[OfFsET: -5]\n[1:02.1239]<1:02.1234>  First word   <1:03.0>",
    )
    .expect("track");
    assert_eq!(t.offset_ms, -5);
    assert_eq!(t.lines[0].ms, 62123);
    assert_eq!(t.lines[0].text, "First word");
}

#[test]
fn tagged_words_seek_adjust_and_repeat() {
    let track = Track::parse(
        Source::Owner,
        "[00:01][00:04]<00:01.200>  Étoile <00:02>月  <00:03>",
    )
    .expect("valid");
    assert_eq!(track.highlight(1199, 0, 9000), Some(("", "Étoile 月")));
    assert_eq!(track.highlight(1200, 0, 9000), Some(("Étoile ", "月")));
    assert_eq!(track.highlight(5000, 0, 9000), Some(("Étoile 月", "")));
    assert_eq!(track.highlight(4500, 0, 9000), Some(("Étoile ", "月")));
    assert_eq!(track.highlight(1000, -1, 9000), None);
    assert_eq!(track.highlight(1000, 1000, 9000), Some(("Étoile 月", "")));
}
#[test]
fn plain_words_follow_song_length() {
    let track = Track::plain("one   two\n\nthree", 8000).expect("valid");
    assert_eq!(track.highlight(1999, 0, 8000), Some(("one   ", "two")));
    assert_eq!(track.highlight(2000, 0, 8000), Some(("one   two", "")));
    assert_eq!(track.highlight(4000, 0, 8000), Some(("three", "")));
    assert!(Track::plain(" \n ", 0).is_none());
}
