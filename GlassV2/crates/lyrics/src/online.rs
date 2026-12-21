//! Built-in online lyric sources (owner-approved): LRCLIB, NetEase, Megalobiz, Lrcmux, Genius. Ported from Glass V1.
//! Pure: the transport is `Http`. Only title, artist and length are ever put in a URL. Nothing here logs.
use crate::{Source, Track, stamp};
use serde_json::Value;

/// `Ok(None)` = the source answered 404 ("has none"); `Err` = it could not be asked or read (offline, HTTP error, odd page).
#[allow(clippy::result_unit_err)]
pub trait Http {
    fn get(&mut self, url: &str) -> Result<Option<String>, ()>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Online {
    Lrclib,
    Netease,
    Megalobiz,
    Lrcmux,
    Genius,
}
impl Online {
    pub const ALL: [Online; 5] = [
        Self::Lrclib,
        Self::Netease,
        Self::Megalobiz,
        Self::Lrcmux,
        Self::Genius,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Lrclib => "lrclib",
            Self::Netease => "netease",
            Self::Megalobiz => "megalobiz",
            Self::Lrcmux => "lrcmux",
            Self::Genius => "genius",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// LRC text that `Track::parse` accepts.
    Synced(String),
    Plain(String),
}

/// Same rules as the owner endpoint: unreserved bytes stay, everything else is %XX.
pub fn escape(value: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn credit_word(inner: &str) -> bool {
    ["feat", "ft", "with"].iter().any(|p| {
        inner
            .strip_prefix(p)
            .map(|r| r.strip_prefix('.').unwrap_or(r))
            .is_some_and(|r| r.starts_with(char::is_whitespace))
    })
}
/// Lowercase words without "(feat. ...)" groups and punctuation, to compare titles between sites.
fn words(s: &str) -> Vec<String> {
    let lower = s.to_lowercase();
    let (mut kept, mut rest) = (String::new(), lower.as_str());
    while let Some(i) = rest.find(['(', '[']) {
        let close = if rest[i..].starts_with('(') { ')' } else { ']' };
        match rest[i + 1..].find(close) {
            Some(j) if credit_word(&rest[i + 1..i + 1 + j]) => {
                kept.push_str(&rest[..i]);
                kept.push(' ');
                rest = &rest[i + j + 2..];
            }
            _ => {
                kept.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
    }
    kept.push_str(rest);
    kept.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The title without a credit in brackets: "(feat. X)", "[ft. X]", "(featuring X)", and
/// "(with X)" when a capitalised name follows a lowercase "with" ("(With Me)" is the title's).
pub fn strip_credits(title: &str) -> String {
    let mut out = String::new();
    let mut rest = title;
    while let Some(i) = rest.find(['(', '[']) {
        let close = if rest[i..].starts_with('(') { ')' } else { ']' };
        let Some(j) = rest[i + 1..].find(close).map(|j| i + 1 + j) else {
            break;
        };
        let inner = &rest[i + 1..j];
        let lower = inner.to_lowercase();
        let credit = ["feat ", "feat. ", "ft ", "ft. ", "featuring "]
            .iter()
            .any(|p| lower.starts_with(p))
            || inner
                .strip_prefix("with ")
                .is_some_and(|n| n.starts_with(char::is_uppercase));
        out.push_str(if credit {
            rest[..i].trim_end()
        } else {
            &rest[..=j]
        });
        rest = &rest[j + 1..];
    }
    out.push_str(rest);
    out.trim().to_owned()
}
/// The song's own title: credits gone, and a trailing " - Remastered 2011" / " - Live ..." / " - Radio Edit" /
/// " - 2009 Version" cut (the sites list the song without it).
pub fn bare(title: &str) -> String {
    let t = strip_credits(title);
    let Some((i, c)) = t
        .char_indices()
        .rfind(|(_, c)| matches!(c, '-' | '\u{2013}' | '\u{2014}'))
    else {
        return t;
    };
    let (head, tail) = (&t[..i], &t[i + c.len_utf8()..]);
    let marked = tail
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| {
            matches!(
                w,
                "remaster"
                    | "remastered"
                    | "live"
                    | "edit"
                    | "remix"
                    | "mix"
                    | "version"
                    | "mono"
                    | "stereo"
                    | "acoustic"
            ) || w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit())
        });
    if marked && head.ends_with(char::is_whitespace) && tail.starts_with(char::is_whitespace) {
        head.trim_end().to_owned()
    } else {
        t
    }
}
/// Every word of the title and one of the artist's (when it has any) is in what the site shows.
fn same(shown: &str, title: &str, artist: &str) -> bool {
    let have = words(shown);
    let (t, a) = (words(&bare(title)), words(artist));
    !t.is_empty()
        && t.iter().all(|w| have.contains(w))
        && (a.is_empty() || a.iter().any(|w| have.contains(w)))
}
/// The source's length (seconds) is within 3 s of the song's, or it gave none.
fn fits(theirs: Option<f64>, secs: u32) -> bool {
    theirs.is_none_or(|t| t <= 0. || secs == 0 || (t - f64::from(secs)).abs() <= 3.)
}
fn found(lrc: Option<&str>, plain: Option<&str>) -> Option<Hit> {
    if let Some(l) = lrc
        && Track::parse(Source::Owner, l).is_some()
    {
        return Some(Hit::Synced(l.to_owned()));
    }
    let p = plain.unwrap_or("").trim();
    (!p.is_empty()).then(|| Hit::Plain(p.to_owned()))
}
fn strip_brackets(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('[') {
        let Some(j) = rest[i..].find(']') else { break };
        out.push_str(&rest[..i]);
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}
/// Plain words are spread over the song later: "[Chorus]" style header lines are not words.
pub fn clean_plain(plain: &str) -> String {
    plain
        .lines()
        .filter(|l| {
            let l = l.trim();
            !(l.starts_with('[') && l.ends_with(']'))
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn json(s: &str) -> Result<Value, ()> {
    serde_json::from_str(s).map_err(drop)
}

fn decode(s: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let hit = tail
            .find(';')
            .filter(|&j| j <= 10)
            .and_then(|j| Some((entity(&tail[..j])?, j)));
        match hit {
            Some((c, j)) => {
                out.push(c);
                rest = &tail[j + 1..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}
fn entity(e: &str) -> Option<char> {
    match e {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let n = e.strip_prefix('#')?;
            char::from_u32(match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            })
        }
    }
}
/// Tags become `repl` (a `<br>` a newline when `br`).
fn text(s: &str, repl: &str, br: bool) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let tag = rest[i + 1..i + j].trim().to_ascii_lowercase();
        let is_br = tag
            .strip_prefix("br")
            .is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphanumeric()));
        out.push_str(if br && is_br { "\n" } else { repl });
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let at = tag.find(&key)? + key.len();
    Some(&tag[at..at + tag[at..].find('"')?])
}
/// Bytes between `from` (just after an opening tag) and its own closing tag, nested same names counted.
/// `lower` is the ASCII-lowercased page (same offsets).
fn inner_len(lower: &str, from: usize, tag: &str) -> usize {
    let (open, close) = (format!("<{tag}"), format!("</{tag}"));
    let (mut depth, mut i) = (1, from);
    while let Some(p) = lower[i..].find('<') {
        let at = i + p;
        let rest = &lower[at..];
        let word = |w: &str| {
            rest.starts_with(w) && !rest[w.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
        };
        if word(&close) {
            depth -= 1;
            if depth == 0 {
                return at - from;
            }
        } else if word(&open) {
            depth += 1;
        }
        i = at + 1;
    }
    lower.len() - from
}

fn lrclib(body: &str) -> Result<Option<Hit>, ()> {
    let v = json(body)?;
    Ok(found(v["syncedLyrics"].as_str(), v["plainLyrics"].as_str()))
}
/// LRCLIB /api/search: the first match with synced lyrics, else the first with plain ones.
fn lrclib_pick(body: &str, title: &str, artist: &str, secs: u32) -> Result<Option<Hit>, ()> {
    let v = json(body)?;
    let mut plain = None;
    for r in v.as_array().ok_or(())? {
        let shown = format!(
            "{} {}",
            r["trackName"].as_str().unwrap_or(""),
            r["artistName"].as_str().unwrap_or("")
        );
        if !same(&shown, title, artist) || !fits(r["duration"].as_f64(), secs) {
            continue;
        }
        match found(r["syncedLyrics"].as_str(), r["plainLyrics"].as_str()) {
            Some(h @ Hit::Synced(_)) => return Ok(Some(h)),
            Some(h) if plain.is_none() => plain = Some(h),
            _ => {}
        }
    }
    Ok(plain)
}
/// Fetch only metadata-matched, explicitly romanized LRCLIB editions.
/// A transliteration must have the same lines and timing, never a translation.
/// Keep the original timeline, including the offset and enhanced word marks.
pub fn romanized(
    http: &mut impl Http,
    title: &str,
    artist: &str,
    secs: u32,
    original: &Track,
) -> Option<Track> {
    let name = bare(title);
    if secs == 0
        || name.trim().is_empty()
        || artist.trim().is_empty()
        || original.source == Source::Plain
    {
        return None;
    }
    let query = format!(
        "https://lrclib.net/api/search?track_name={}&artist_name={}",
        escape(&name),
        escape(artist)
    );
    let body = http.get(&query).ok()??;
    let rows = json(&body).ok()?;
    let expected = words(&name);
    let performer = words(artist);
    for row in rows.as_array()?.iter().take(30) {
        let mut label = words(row["trackName"].as_str().unwrap_or_default());
        if !matches!(
            label.pop().as_deref(),
            Some("romanized" | "romanised" | "romaji" | "romanization" | "romanisation")
        ) || label != expected
            || words(row["artistName"].as_str().unwrap_or_default()) != performer
            || row["duration"]
                .as_f64()
                .is_none_or(|s| (s - f64::from(secs)).abs() > 2.)
        {
            continue;
        }
        let Some(mut track) = row["syncedLyrics"]
            .as_str()
            .and_then(|s| Track::parse(Source::Lrclib, s))
        else {
            continue;
        };
        if track.lines.len() != original.lines.len() {
            continue;
        }
        let offset = track.offset_ms;
        let valid = track
            .lines
            .iter_mut()
            .zip(&original.lines)
            .all(|(line, source)| {
                if (line.ms - offset).abs_diff(source.ms - original.offset_ms) > 600
                    || line.text.is_empty() != source.text.is_empty()
                    || line.text.len() > 8192
                    || line
                        .text
                        .chars()
                        .any(|c| c.is_alphabetic() && c > '\u{024f}')
                {
                    return false;
                }
                line.ms = source.ms;
                // Re-map enhanced timestamps only at matching word boundaries.
                let mut marks = Vec::new();
                if !source.starts.is_empty() {
                    let mut words = line
                        .text
                        .match_indices(|c: char| !c.is_whitespace())
                        .filter(|(i, _)| *i == 0 || line.text[..*i].ends_with(char::is_whitespace));
                    let mut last = 0;
                    for &(t, pos) in source.starts.iter() {
                        let end = if pos == 0 {
                            0
                        } else if pos == source.text.len() {
                            line.text.len()
                        } else {
                            if !source.text[..pos].ends_with(char::is_whitespace) {
                                return false;
                            }
                            for _ in source.text[last..pos].split_whitespace() {
                                if words.next().is_none() {
                                    return false;
                                }
                            }
                            let Some((next, _)) = words.clone().next() else {
                                return false;
                            };
                            next
                        };
                        marks.push((t, end));
                        last = pos;
                    }
                    if line.text.split_whitespace().count()
                        != source.text.split_whitespace().count()
                    {
                        return false;
                    }
                }
                line.starts = marks.into();
                true
            });
        if valid {
            track.offset_ms = original.offset_ms;
            return Some(track);
        }
    }
    None
}

#[test]
fn romanized_only_accepts_aligned_editions() {
    struct Reply(&'static str);
    impl Http for Reply {
        fn get(&mut self, _: &str) -> Result<Option<String>, ()> {
            Ok(Some(serde_json::json!([{"trackName":"Example (Romanized)", "artistName":"Demo", "duration":120, "syncedLyrics": self.0}]).to_string()))
        }
    }
    let track = Track::parse(Source::Local, "[offset:50]\n[00:02]<00:02>एक <00:03>दो")
        .expect("timed input");
    let result = romanized(&mut Reply("[00:02.2]ek do"), "Example", "Demo", 120, &track)
        .expect("timed input");
    assert_eq!(result.offset_ms, 50);
    assert_eq!(result.lines[0].ms, 2000);
    assert_eq!(&*result.lines[0].starts, &[(0, 0), (1000, 3)]);
    for bad in ["[00:02]one", "[00:10]ek do", "[00:02]एक दो"] {
        assert!(romanized(&mut Reply(bad), "Example", "Demo", 120, &track).is_none());
    }
    assert!(
        romanized(
            &mut Reply("[00:02]ek do"),
            "Example",
            "Different",
            120,
            &track
        )
        .is_none()
    );
}

/// NetEase search: the id of the first song that matches. A code other than 200 (-462: it wants a phone check) is a failure.
fn netease_pick(body: &str, title: &str, artist: &str, secs: u32) -> Result<Option<u64>, ()> {
    let v = json(body)?;
    if v.get("code").is_some_and(|c| c.as_f64() != Some(200.)) {
        return Err(());
    }
    for s in v["result"]["songs"].as_array().into_iter().flatten() {
        let by = s["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| a["name"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ");
        let shown = format!("{} {by}", s["name"].as_str().unwrap_or(""));
        let theirs = s["duration"].as_f64().map(|d| d / 1000.);
        if let Some(id) = s["id"].as_u64()
            && same(&shown, title, artist)
            && fits(theirs, secs)
        {
            return Ok(Some(id));
        }
    }
    Ok(None)
}
fn netease(body: &str) -> Result<Option<Hit>, ()> {
    let v = json(body)?;
    let lrc = v["lrc"]["lyric"].as_str();
    Ok(found(lrc, lrc.map(strip_brackets).as_deref()))
}
/// Megalobiz search page: `<a href="/lrc/maker/Title-by-Artist.123">Title by Artist ... [03:20.00]</a>`.
fn megalobiz_pick(html: &str, title: &str, artist: &str, secs: u32) -> Option<String> {
    let mut rest = html;
    while let Some(i) = rest.find("<a") {
        let after = &rest[i + 2..];
        let gt = after.find('>')?;
        let tag = &after[..gt];
        rest = &after[gt + 1..];
        let Some(href) = attr(tag, "href").filter(|h| {
            tag.starts_with(char::is_whitespace)
                && h.starts_with("/lrc/maker/")
                && h.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
        }) else {
            continue;
        };
        let end = rest.find("</a>")?;
        let shown = decode(&text(&rest[..end], " ", false));
        rest = &rest[end + 4..];
        let theirs = shown
            .split('[')
            .skip(1)
            .find_map(|p| stamp(p.split_once(']')?.0))
            .map(|ms| ms as f64 / 1000.);
        if same(&shown, title, artist) && fits(theirs, secs) {
            return Some(href.to_owned());
        }
    }
    None
}
/// Megalobiz song page: `<div id="lrc_<id>_details">[00:01.00] ...<br>...</div>`. A page without it changed: a failure.
fn megalobiz(html: &str, href: &str) -> Result<Option<Hit>, ()> {
    let id = href
        .rsplit('.')
        .next()
        .filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(())?;
    let at = html.find(&format!("id=\"lrc_{id}_details\"")).ok_or(())?;
    let body = &html[at + html[at..].find('>').ok_or(())? + 1..];
    let lrc = decode(&text(
        &body[..body.find("</div>").unwrap_or(body.len())],
        "",
        true,
    ));
    Ok(found(Some(&lrc), Some(&strip_brackets(&lrc))))
}
/// Lrcmux /get: `{"track":{"duration":200},"lines":[{"text":"...","start":14075}]}` (start in ms).
fn lrcmux(body: &str, secs: u32) -> Result<Option<Hit>, ()> {
    let v = json(body)?;
    if !fits(v["track"]["duration"].as_f64(), secs) {
        return Ok(None);
    }
    let Some(lines) = v["lines"].as_array().filter(|l| !l.is_empty()) else {
        return Ok(None);
    };
    let (mut lrc, mut plain) = (String::new(), String::new());
    for l in lines {
        let t = l["text"].as_str().unwrap_or("").trim();
        plain = format!("{plain}{t}\n");
        if let Some(ms) = l["start"].as_f64() {
            let ms = ms.max(0.) as u64;
            lrc = format!(
                "{lrc}[{:02}:{:02}.{:02}] {t}\n",
                ms / 60000,
                ms / 1000 % 60,
                ms % 1000 / 10
            );
        }
    }
    Ok(found(Some(&lrc), Some(&plain)))
}
/// Genius search: the url of the first song that matches (it must stay on genius.com).
fn genius_pick(body: &str, title: &str, artist: &str) -> Result<Option<String>, ()> {
    let v = json(body)?;
    for s in v["response"]["sections"].as_array().ok_or(())? {
        if s["type"] != "song" {
            continue;
        }
        for h in s["hits"].as_array().into_iter().flatten() {
            let r = &h["result"];
            let shown = format!(
                "{} {}",
                r["title"].as_str().unwrap_or(""),
                r["primary_artist"]["name"].as_str().unwrap_or("")
            );
            if let Some(url) = r["url"].as_str()
                && url.starts_with("https://genius.com/")
                && same(&shown, title, artist)
            {
                return Ok(Some(url.to_owned()));
            }
        }
    }
    Ok(None)
}
/// Genius song page: `<div data-lyrics-container="true">` blocks; "you might also like" (data-exclude-from-selection) bits dropped.
fn genius(html: &str) -> Result<Option<Hit>, ()> {
    let lower = html.to_ascii_lowercase();
    let (mut parts, mut from) = (vec![], 0);
    while let Some(p) = lower[from..].find("data-lyrics-container=\"true\"") {
        let at = from + p;
        let Some(gt) = lower[at..].find('>') else {
            break;
        };
        let start = at + gt + 1;
        let n = inner_len(&lower, start, "div");
        let mut inner = html[start..start + n].to_owned();
        for _ in 0..256 {
            let Some(p) = inner.find("data-exclude-from-selection=\"true\"") else {
                break;
            };
            let Some(s) = inner[..p].rfind('<') else {
                break;
            };
            let name: String = inner[s + 1..]
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            let Some(gt) = inner[p..].find('>').filter(|_| !name.is_empty()) else {
                break;
            };
            let body = p + gt + 1;
            let close = body
                + inner_len(
                    &inner.to_ascii_lowercase(),
                    body,
                    &name.to_ascii_lowercase(),
                );
            let end = inner[close..]
                .find('>')
                .map_or(inner.len(), |g| close + g + 1);
            inner.replace_range(s..end, "");
        }
        parts.push(decode(&text(&inner, "", true)).trim().to_owned());
        from = start + n;
    }
    if parts.is_empty() {
        return Err(());
    }
    let mut t = parts.join("\n\n");
    // "12 Contributors ... Lyrics\n" header
    let digits = t.trim_start_matches(|c: char| c.is_ascii_digit());
    let named = digits.trim_start();
    if digits.len() < t.len()
        && named.len() < digits.len()
        && named.starts_with("Contributor")
        && let Some(i) = named.find("Lyrics\n")
    {
        t = named[i + 7..].to_owned();
    }
    if let Some(r) = t.trim_end().strip_suffix("Embed") {
        t = r
            .trim_end()
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .to_owned();
    }
    let mut t: String = t
        .chars()
        .map(|c| match c {
            '\u{a0}' | '\u{2000}'..='\u{200b}' | '\u{3000}' | '\u{feff}' => ' ',
            c => c,
        })
        .collect();
    while t.contains("\n\n\n") {
        t = t.replace("\n\n\n", "\n\n");
    }
    let t = t.trim();
    Ok((t.split_whitespace().count() >= 5).then(|| Hit::Plain(t.to_owned())))
}

/// Ask one source. `Ok(None)` = it has none for the song; `Err` = it could not be asked or read.
#[allow(clippy::result_unit_err)]
pub fn ask(
    http: &mut impl Http,
    src: Online,
    title: &str,
    artist: &str,
    secs: u32,
) -> Result<Option<Hit>, ()> {
    let (q, a) = (escape(title), escape(artist));
    match src {
        Online::Lrclib => {
            let url = format!(
                "https://lrclib.net/api/get?track_name={q}&artist_name={a}&duration={secs}"
            );
            if let Some(b) = http.get(&url)?
                && let Some(h) = lrclib(&b)?
            {
                return Ok(Some(h));
            }
            let url = format!(
                "https://lrclib.net/api/search?track_name={}&artist_name={a}",
                escape(&bare(title))
            );
            http.get(&url)?
                .map_or(Ok(None), |b| lrclib_pick(&b, title, artist, secs))
        }
        Online::Netease => {
            let url = format!(
                "https://music.163.com/api/search/pc?s={}&type=1&limit=10&offset=0",
                escape(&format!("{title} {artist}"))
            );
            let Some(b) = http.get(&url)? else {
                return Ok(None);
            };
            let Some(id) = netease_pick(&b, title, artist, secs)? else {
                return Ok(None);
            };
            http.get(&format!(
                "https://music.163.com/api/song/lyric?id={id}&lv=1"
            ))?
            .map_or(Ok(None), |b| netease(&b))
        }
        Online::Megalobiz => {
            let url = format!(
                "https://www.megalobiz.com/search/all?qry={}",
                escape(&format!("{artist} {title}")).replace("%20", "+")
            );
            let Some(b) = http.get(&url)? else {
                return Ok(None);
            };
            let Some(href) = megalobiz_pick(&b, title, artist, secs) else {
                return Ok(None);
            };
            http.get(&format!("https://www.megalobiz.com{href}"))?
                .map_or(Ok(None), |b| megalobiz(&b, &href))
        }
        Online::Lrcmux => http
            .get(&format!(
                "https://api.lrcmux.dev/get?artist={a}&title={q}&format=json&level=line"
            ))?
            .map_or(Ok(None), |b| lrcmux(&b, secs)),
        Online::Genius => {
            let url = format!(
                "https://genius.com/api/search/multi?q={}",
                escape(&format!("{title} {artist}"))
            );
            let Some(b) = http.get(&url)? else {
                return Ok(None);
            };
            let Some(page) = genius_pick(&b, title, artist)? else {
                return Ok(None);
            };
            http.get(&page)?.map_or(Ok(None), |b| genius(&b))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    enum R {
        Body(&'static str),
        Missing,
        Fail,
    }
    /// url prefix -> answer; every url asked is kept.
    pub(crate) struct Mock(Vec<(&'static str, R)>, Vec<String>);
    impl Http for Mock {
        fn get(&mut self, url: &str) -> Result<Option<String>, ()> {
            self.1.push(url.to_owned());
            match self.0.iter().find(|(p, _)| url.starts_with(p)) {
                Some((_, R::Body(b))) => Ok(Some((*b).to_owned())),
                Some((_, R::Missing)) | None => Ok(None),
                Some((_, R::Fail)) => Err(()),
            }
        }
    }
    fn synced(h: Option<Hit>) -> String {
        match h {
            Some(Hit::Synced(s)) => s,
            other => panic!("not synced: {other:?}"),
        }
    }
    const SUN: (&str, &str, u32) = ("Here Comes the Sun - Remastered 2009", "The Beatles", 185);
    #[test]
    fn lrclib_get_then_search_with_remaster_title() {
        let get = r#"{"plainLyrics":"one\ntwo","syncedLyrics":"[00:01.50] one\n[00:04.00] two"}"#;
        let mut m = Mock(vec![("https://lrclib.net/api/get?", R::Body(get))], vec![]);
        assert!(
            synced(ask(&mut m, Online::Lrclib, SUN.0, SUN.1, SUN.2).expect("ok")).contains("two")
        );
        assert_eq!(
            m.1,
            [
                "https://lrclib.net/api/get?track_name=Here%20Comes%20the%20Sun%20-%20Remastered%202009&artist_name=The%20Beatles&duration=185"
            ]
        );
        let ls = r#"[{"trackName":"Here Comes The Sun","artistName":"The Beatles","duration":240.0,"syncedLyrics":"[00:01.00] x\n[00:02.00] y"},
{"trackName":"Here Comes The Sun","artistName":"The Beatles","duration":187.4,"plainLyrics":"plain","syncedLyrics":null},
{"trackName":"Here Comes The Sun - 2019 Mix","artistName":"The Beatles / The Beatles","duration":185.6,"syncedLyrics":"[00:15.63] Here comes the sun\n[00:19.18] and I say"}]"#;
        let mut m = Mock(
            vec![
                ("https://lrclib.net/api/get?", R::Missing),
                ("https://lrclib.net/api/search?", R::Body(ls)),
            ],
            vec![],
        );
        let lrc = synced(ask(&mut m, Online::Lrclib, SUN.0, SUN.1, SUN.2).expect("ok"));
        assert!(lrc.contains("and I say") && !lrc.contains("[00:01.00] x"));
        assert!(m.1[1].contains("track_name=Here%20Comes%20the%20Sun&artist_name"));
        assert_eq!(lrclib_pick("[]", "a", "b", 1), Ok(None));
        let only_plain = r#"[{"trackName":"Here Comes The Sun","artistName":"The Beatles","duration":187.4,"plainLyrics":"plain"}]"#;
        assert_eq!(
            lrclib_pick(only_plain, SUN.0, SUN.1, 185),
            Ok(Some(Hit::Plain("plain".into())))
        );
        assert_eq!(
            lrclib(r#"{"instrumental":true,"plainLyrics":null,"syncedLyrics":null}"#),
            Ok(None)
        );
        let mut down = Mock(vec![("https://lrclib.net/", R::Fail)], vec![]);
        assert_eq!(ask(&mut down, Online::Lrclib, SUN.0, SUN.1, SUN.2), Err(()));
    }
    #[test]
    fn netease_pick_refusal_and_lyric() {
        let ne = r#"{"result":{"songs":[{"id":11,"name":"Blinding Lights","artists":[{"name":"Someone Else"}],"duration":200040},
{"id":12,"name":"Blinding Lights (Remix)","artists":[{"name":"The Weeknd"}],"duration":260000},
{"id":13,"name":"Blinding Lights","artists":[{"name":"The Weeknd"}],"duration":200040}]},"code":200}"#;
        let lyric = r#"{"lrc":{"version":3,"lyric":"[00:00.000] by : x\n[00:12.340]one\n[00:15.000]two\n"},"code":200}"#;
        let mut m = Mock(
            vec![
                ("https://music.163.com/api/search/pc?", R::Body(ne)),
                (
                    "https://music.163.com/api/song/lyric?id=13&lv=1",
                    R::Body(lyric),
                ),
            ],
            vec![],
        );
        assert!(
            synced(
                ask(
                    &mut m,
                    Online::Netease,
                    "Blinding Lights",
                    "The Weeknd",
                    200
                )
                .expect("ok")
            )
            .contains("one")
        );
        assert!(m.1[0].contains("s=Blinding%20Lights%20The%20Weeknd&type=1"));
        let mut refused = Mock(
            vec![(
                "https://music.163.com/",
                R::Body(r#"{"code":-462,"data":{}}"#),
            )],
            vec![],
        );
        assert_eq!(ask(&mut refused, Online::Netease, "a", "b", 1), Err(()));
    }
    #[test]
    fn megalobiz_pick_length_and_page() {
        let mz = r#"<a class="entity_name" href="/lrc/maker/Other-Song.1">Other Song by The Weeknd [03:20.00]</a><a class="entity_name" href="/lrc/maker/Blinding-Lights-by-The-Weeknd.4242"><span>Blinding Lights</span> by The Weeknd ( lyrics ) [03:20.15]</a>"#;
        let page = r#"<div class="lyrics_details" id="lrc_4242_details">[ar:The Weeknd]<br>[00:14.07] Yeah<br />[00:27.67] I&#39;ve been tryna call</div>"#;
        let mut m = Mock(
            vec![
                (
                    "https://www.megalobiz.com/search/all?qry=The+Weeknd+Blinding+Lights",
                    R::Body(mz),
                ),
                (
                    "https://www.megalobiz.com/lrc/maker/Blinding-Lights-by-The-Weeknd.4242",
                    R::Body(page),
                ),
            ],
            vec![],
        );
        let lrc = synced(
            ask(
                &mut m,
                Online::Megalobiz,
                "Blinding Lights",
                "The Weeknd",
                200,
            )
            .expect("ok"),
        );
        assert!(lrc.contains("I've been tryna call"));
        let mut m = Mock(
            vec![("https://www.megalobiz.com/search", R::Body(mz))],
            vec![],
        );
        assert_eq!(
            ask(
                &mut m,
                Online::Megalobiz,
                "Blinding Lights",
                "The Weeknd",
                260
            ),
            Ok(None)
        );
        assert_eq!(megalobiz("<p>changed</p>", "/lrc/maker/x.4242"), Err(()));
    }
    #[test]
    fn lrcmux_times_and_length() {
        let body = r#"{"track":{"title":"Blinding Lights","duration":200},"meta":{"level":"line"},"lines":[{"text":"Yeah","start":14075},{"text":"I've been tryna call","start":27672}]}"#;
        let mut m = Mock(
            vec![(
                "https://api.lrcmux.dev/get?artist=The%20Weeknd&title=Blinding%20Lights&format=json&level=line",
                R::Body(body),
            )],
            vec![],
        );
        let lrc =
            synced(ask(&mut m, Online::Lrcmux, "Blinding Lights", "The Weeknd", 200).expect("ok"));
        assert!(lrc.starts_with("[00:14.07] Yeah\n[00:27.67] I've"));
        assert_eq!(
            ask(&mut m, Online::Lrcmux, "Blinding Lights", "The Weeknd", 260),
            Ok(None)
        );
    }
    #[test]
    fn genius_search_and_page_with_exclude_block() {
        let gs = r#"{"meta":{"status":200},"response":{"sections":[{"type":"top_hit","hits":[]},{"type":"song","hits":[{"type":"song","result":{"title":"Blinding Lights","url":"https://genius.com/The-weeknd-blinding-lights-lyrics","primary_artist":{"name":"The Weeknd"}}}]}]}}"#;
        let page = r##"<div data-lyrics-container="true" class="Lyrics"><div data-exclude-from-selection="true"><div>12 Contributors</div>Ad</div>[Verse 1]<br>I&#x27;ve been tryna call<br><a href="#"><span>I&#x27;ve been on my own for long enough</span></a><br>Maybe you can show me how to love, maybe</div><div data-lyrics-container="true">[Chorus]<br>I said, ooh, I&#x27;m blinded by the lights</div>"##;
        let mut m = Mock(
            vec![
                (
                    "https://genius.com/api/search/multi?q=Blinding%20Lights%20The%20Weeknd",
                    R::Body(gs),
                ),
                (
                    "https://genius.com/The-weeknd-blinding-lights-lyrics",
                    R::Body(page),
                ),
            ],
            vec![],
        );
        let Some(Hit::Plain(t)) =
            ask(&mut m, Online::Genius, "Blinding Lights", "The Weeknd", 200).expect("ok")
        else {
            panic!("plain expected")
        };
        assert!(!t.contains("Contributors") && !t.contains("Ad\n"));
        assert!(t.contains("I've been on my own for long enough") && t.contains("\n\n[Chorus]"));
        assert!(!clean_plain(&t).contains("[Chorus]"));
        assert_eq!(genius_pick(gs, "Save Your Tears", "The Weeknd"), Ok(None));
        assert_eq!(genius("<p>changed</p>"), Err(()));
    }
    #[test]
    fn matching_and_titles() {
        assert!(same(
            "Blinding Lights (feat. X) The Weeknd",
            "Blinding Lights",
            "The Weeknd"
        ));
        assert!(!same("Blinding", "Blinding Lights", "The Weeknd"));
        assert!(same("Here Comes the Sun The Beatles", SUN.0, "The Beatles"));
        assert!(same(
            "Wonderwall Oasis",
            "Wonderwall - Live at Knebworth",
            "Oasis"
        ));
        assert!(same(
            "Self Control Frank Ocean",
            "Self Control",
            "Frank Ocean"
        ));
        assert!(same(
            "Here Comes the Sun - Remastered 2009 The Beatles",
            SUN.0,
            "The Beatles"
        ));
        assert_eq!(bare("Rock - Paper"), "Rock - Paper");
        assert_eq!(bare("Hold On (With Me)"), "Hold On (With Me)");
        assert_eq!(bare("Sunflower (with Swae Lee)"), "Sunflower");
        assert_eq!(bare("My Only Vice (feat. Someone)"), "My Only Vice");
        assert_eq!(bare(SUN.0), "Here Comes the Sun");
    }
    #[test]
    fn only_title_artist_and_length_leave() {
        let mut m = Mock(vec![], vec![]);
        for s in Online::ALL {
            assert_eq!(ask(&mut m, s, "Ti tle&x", "Ar/tist", 99), Ok(None));
        }
        for u in &m.1 {
            let q = u.split_once('?').map_or("", |p| p.1);
            for pair in q.split('&') {
                let k = pair.split_once('=').map_or(pair, |p| p.0);
                assert!(
                    [
                        "track_name",
                        "artist_name",
                        "duration",
                        "s",
                        "type",
                        "limit",
                        "offset",
                        "qry",
                        "artist",
                        "title",
                        "format",
                        "level",
                        "q"
                    ]
                    .contains(&k),
                    "{u}"
                );
                assert!(!pair.contains(' '));
            }
            assert!(u.starts_with("https://") && u.is_ascii());
        }
        assert!(m.1[0].contains("Ti%20tle%26x") && m.1[0].contains("Ar%2Ftist"));
        assert_eq!(Online::from_id("genius"), Some(Online::Genius));
        assert_eq!(Online::from_id("kugou"), None);
    }
}
