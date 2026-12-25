//! The privacy gate. `Ai::ask` runs every outgoing text through `clean`, so no caller can skip it.
//! Masked: secrets (passwords, keys, tokens, emails, serials, product and BitLocker keys, card
//! numbers, IP/MAC addresses, account SIDs) and the titles of the windows open right now.
//! Kept, by the owner's choice (2026-12-19): app names and usage, file and folder names and paths,
//! times, specs, drivers, programs, city and time zone, the Windows account name, Wi-Fi and
//! Bluetooth names. So unlike ModePicker's `scrub`, there is no name list and no %USERPROFILE% rule.
//! The secret matchers are ModePicker's (V1 `Scrub`), each with its V1 regex in a comment.

use crate::Title;

/// Masks window titles first, then secrets.
pub fn clean(text: &str, titles: &[Title]) -> String {
    mask(text, titles, &mut Vec::new())
}

/// `clean`, with each title match numbered `<window N>`; `windows[N - 1]` keeps the original so
/// `restore` can put it back on this PC. Memory only: never log or save `windows`.
pub fn mask(text: &str, titles: &[Title], windows: &mut Vec<String>) -> String {
    let parts = title_parts(titles);
    // One pass over every title part (longest first), so a later part can't match inside a token.
    let mut t = sub(
        &text.chars().collect::<Vec<char>>(),
        |t, i| {
            parts
                .iter()
                .find_map(|(n, _)| whole_at(t, i, n))
                .map(|mut e| {
                    // A title starting inside the match and running past it is hidden with it.
                    let mut j = i + 1;
                    while j < e {
                        let over = parts.iter().filter_map(|(n, _)| whole_at(t, j, n)).max();
                        e = e.max(over.unwrap_or(e));
                        j += 1;
                    }
                    (e, None)
                })
        },
        |m, _| {
            let escaped = parts
                .iter()
                .any(|(n, escaped)| *escaped && name_at(m, 0, n) == Some(m.len()));
            let mut m: String = m.iter().collect();
            // Kept as it reads, so `restore` never shows backslashes.
            if escaped
                && m.contains('\\')
                && let Ok(plain) = serde_json::from_str(&format!("\"{m}\""))
            {
                m = plain;
            }
            let k = match windows.iter().position(|w| *w == m) {
                Some(k) => k,
                None => {
                    windows.push(m);
                    windows.len() - 1
                }
            };
            format!("<window {}>", k + 1)
        },
    );
    t = sub(&t, email, |_, _| "<email>".into());
    for (rule, token) in SECRETS {
        t = sub(&t, rule, |_, g| {
            token.replace("$1", &g.iter().collect::<String>())
        });
    }
    t.into_iter().collect()
}

/// Puts back the window names `mask` hid, for showing on this PC only. A placeholder the AI
/// changed or made up is never shown raw: a window reads "an open window", a secret "(hidden)".
pub fn restore(text: &str, windows: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let inner = rest[1..]
            .find('>')
            .filter(|&e| e <= 24)
            .map(|e| (rest[1..=e].trim().to_ascii_lowercase(), e + 2));
        let put = inner.and_then(|(inner, len)| {
            let word = match inner.strip_prefix("window") {
                Some(n) => n
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| windows.get(n.wrapping_sub(1)))
                    .map_or("an open window", String::as_str),
                None if TOKENS.contains(&inner.as_str()) => "(hidden)",
                None => return None,
            };
            Some((word, len))
        });
        match put {
            Some((word, len)) => {
                out.push_str(word);
                rest = &rest[len..];
            }
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What `mask` writes for a secret (`restore` hides any the AI repeats).
const TOKENS: [&str; 10] = [
    "email",
    "secret",
    "product key",
    "recovery key",
    "card",
    "serial",
    "mac",
    "hex",
    "ip",
    "sid",
];

/// Windows titles read "<document or chat> - <App>", in either order: the whole title and every
/// part are private, unless it is one of that window's own app names (no names: all private).
/// Each piece is also matched as JSON writes it; the flag marks those, for `restore`.
/// shortcut: one-character titles pass, only known separators are split (the whole title is still
/// masked), and text without spaces (Chinese, Japanese) is only masked when it stands alone;
/// revisit if a real app needs more.
fn title_parts(titles: &[Title]) -> Vec<(Vec<char>, bool)> {
    let mut out: Vec<(Vec<char>, bool)> = Vec::new();
    for window in titles {
        // As written, and without the invisible marks.
        let mut pieces = Vec::new();
        let clean = window.text.replace(invisible, "");
        let mut norms = [window.text.clone(), clean];
        for norm in &mut norms {
            pieces.push(norm.trim().to_owned());
            for sep in [" — ", " – ", " | ", " · ", " • "] {
                *norm = norm.replace(sep, " - ");
            }
            pieces.extend(norm.split(" - ").map(|p| p.trim().to_owned()));
        }
        let mut pieces: Vec<&str> = pieces.iter().map(String::as_str).collect();
        // Then each without its decorations.
        for i in 0..pieces.len() {
            let p = bare(pieces[i]);
            pieces.push(p);
            // "Salary review.docx" is also typed "Salary review".
            if let Some((stem, ext)) = p.rsplit_once('.')
                && (1..=5).contains(&ext.len())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                pieces.push(stem);
            }
        }
        for p in pieces {
            if p.chars().count() < 2 || own_name(p, &window.app) {
                continue;
            }
            let json = serde_json::Value::from(p).to_string();
            let json = &json[1..json.len() - 1];
            // As serializers that keep to ASCII write it.
            let ascii: String = json
                .chars()
                .map(|c| {
                    if c.is_ascii() {
                        c.to_string()
                    } else {
                        c.encode_utf16(&mut [0; 2])
                            .iter()
                            .map(|u| format!("\\u{u:04x}"))
                            .collect()
                    }
                })
                .collect();
            for (form, escaped) in [(p, false), (json, true), (&ascii, true)] {
                let form: Vec<char> = form.chars().collect();
                if !out.iter().any(|o| o.0 == form) {
                    out.push((form, escaped));
                }
            }
        }
    }
    // Longest first, so a whole title goes before its parts.
    out.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    out
}

/// Zero-width and direction marks that apps slip into titles.
fn invisible(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// A title piece without unsaved marks, counters, "@"/"#", stray separators or Edge's tab count.
fn bare(mut p: &str) -> &str {
    let mark = |c: char| c.is_whitespace() || "*●•·@#-–—|".contains(c);
    let count = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'+');
    loop {
        let mut q = p.trim_matches(mark);
        if let Some((n, rest)) = q.strip_prefix('(').and_then(|r| r.split_once(')'))
            && count(n)
        {
            q = rest;
        }
        if let Some((rest, n)) = q.strip_suffix(')').and_then(|r| r.rsplit_once('('))
            && count(n)
        {
            q = rest;
        }
        if let Some((rest, n)) = q
            .strip_suffix(" more pages")
            .or_else(|| q.strip_suffix(" more page"))
            .and_then(|r| r.rsplit_once(" and "))
            && count(n)
        {
            q = rest;
        }
        if q == p {
            return p;
        }
        p = q;
    }
}

/// Is `p` the app's name, with or without a leading "Microsoft "?
fn own_name(p: &str, app: &[String]) -> bool {
    let p = p.to_lowercase();
    app.iter().any(|a| {
        let a = a.to_lowercase();
        p == a || a.strip_prefix("microsoft ") == Some(p.as_str())
    })
}

/// Does the text before `i` end in a JSON escape (`\n`, `\u001f`)? Its last letter is no word.
fn after_escape(t: &[char], i: usize) -> bool {
    (i >= 2 && t[i - 2] == '\\' && "nrtbf".contains(t[i - 1]))
        || (i >= 6 && t[i - 6] == '\\' && t[i - 5] == 'u' && t[i - 4..i].iter().all(|&c| hex(c)))
}

/// A key a provider could have issued: ^[A-Za-z0-9_.\-]{20,200}$ (V1 `Gemini.LooksLikeKey`).
/// Anything else is refused before it can reach an HTTP header.
pub fn looks_like_key(s: &str) -> bool {
    (20..=200).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

const SECRETS: [(Rule, &str); 18] = [
    (bearer, "Bearer <secret>"),
    (assignment, "$1=<secret>"),
    (google_key, "<secret>"),
    (vendor_token, "<secret>"),
    (product_key, "<product key>"),
    (recovery_key, "<recovery key>"),
    (card, "<card>"),
    (serial, "serial <serial>"),
    (mac, "<mac>"),
    (usb_serial, "$1<serial>"),
    (hex_mac, "<mac>"),
    (long_hex, "<hex>"),
    (base64ish, "<secret>"),
    (ipv4, "<ip>"),
    (ipv6_full, "<ip>"),
    (ipv6_short, "<ip>"),
    (flag, "$1 <secret>"),
    (sid, "<sid>"),
];

// \b\d(?:[ -]?\d){12,18}\b passing the Luhn check (a payment card number).
fn card(t: &[char], i: usize) -> Option<Hit> {
    if !edge(t, i) || !at(t, i).is_some_and(digit) {
        return None;
    }
    let (mut j, mut end, mut d) = (i, i, Vec::new());
    while let Some(c) = at(t, j) {
        if digit(c) {
            d.push(c as u32 - '0' as u32);
            j += 1;
            end = j;
        } else if matches!(c, ' ' | '-') && at(t, j + 1).is_some_and(digit) {
            j += 1;
        } else {
            break;
        }
        if d.len() > 19 {
            return None;
        }
    }
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(k, &x)| match (k % 2, x * 2) {
            (1, y) if y > 9 => y - 9,
            (1, y) => y,
            _ => x,
        })
        .sum();
    (d.len() >= 13 && edge(t, end) && sum.is_multiple_of(10)).then_some((end, None))
}

/// End of the match and the span of group 1.
type Hit = (usize, Option<(usize, usize)>);
type Rule = fn(&[char], usize) -> Option<Hit>;

/// Leftmost, non-overlapping replace, like Regex.Replace (lookbehinds see the input text).
fn sub(
    t: &[char],
    at: impl Fn(&[char], usize) -> Option<Hit>,
    mut rep: impl FnMut(&[char], &[char]) -> String,
) -> Vec<char> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        match at(t, i) {
            Some((e, g)) if e > i => {
                let g = g.map_or(&[][..], |(a, b)| &t[a..b]);
                out.extend(rep(&t[i..e], g).chars());
                i = e;
            }
            _ => {
                out.push(t[i]);
                i += 1;
            }
        }
    }
    out
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn hex(c: char) -> bool {
    c.is_ascii_hexdigit()
}
fn digit(c: char) -> bool {
    c.is_ascii_digit()
}
fn at(t: &[char], i: usize) -> Option<char> {
    t.get(i).copied()
}
fn prev(t: &[char], i: usize) -> Option<char> {
    i.checked_sub(1).map(|j| t[j])
}
/// \b
fn edge(t: &[char], i: usize) -> bool {
    prev(t, i).is_some_and(word) != at(t, i).is_some_and(word)
}
fn run(t: &[char], i: usize, f: impl Fn(char) -> bool) -> usize {
    let mut j = i;
    while j < t.len() && f(t[j]) {
        j += 1;
    }
    j
}
/// An ASCII literal; `ci` = (?i).
fn lit(t: &[char], i: usize, s: &str, ci: bool) -> Option<usize> {
    let mut j = i;
    for c in s.chars() {
        let d = at(t, j)?;
        if d != c && !(ci && d.eq_ignore_ascii_case(&c)) {
            return None;
        }
        j += 1;
    }
    Some(j)
}
fn name_at(t: &[char], i: usize, n: &[char]) -> Option<usize> {
    let s = t.get(i..i + n.len())?;
    s.iter()
        .zip(n)
        .all(|(a, b)| a == b || a.to_lowercase().eq(b.to_lowercase()))
        .then_some(i + n.len())
}
/// `name_at`, whole words only, so a short title part can't eat the middle of a word.
fn whole_at(t: &[char], i: usize, n: &[char]) -> Option<usize> {
    let e = name_at(t, i, n)?;
    let starts = !word(n[0]) || !prev(t, i).is_some_and(word) || after_escape(t, i);
    let ends = !word(n[n.len() - 1]) || !at(t, e).is_some_and(word);
    (starts && ends).then_some(e)
}
/// `n` groups of `size` chars matching `f`, joined by a char matching `sep`.
fn groups(
    t: &[char],
    i: usize,
    n: usize,
    size: usize,
    sep: fn(char) -> bool,
    f: fn(char) -> bool,
) -> Option<usize> {
    let mut j = i;
    for g in 0..n {
        if g > 0 {
            if !at(t, j).is_some_and(sep) {
                return None;
            }
            j += 1;
        }
        if !t.get(j..j + size)?.iter().all(|&c| f(c)) {
            return None;
        }
        j += size;
    }
    Some(j)
}

// [A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}
fn email(t: &[char], i: usize) -> Option<Hit> {
    let j = run(t, i, |c| c.is_ascii_alphanumeric() || "._%+-".contains(c));
    if j == i || at(t, j) != Some('@') {
        return None;
    }
    let d = j + 1;
    let end = run(t, d, |c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    (d + 1..end).rev().find_map(|p| {
        let e = run(t, p + 1, |c| c.is_ascii_alphabetic());
        (t[p] == '.' && e - p > 2).then_some((e, None))
    })
}

// Bearer\s+[A-Za-z0-9._~+/=\-]{8,}  (?i)
fn bearer(t: &[char], i: usize) -> Option<Hit> {
    let j = lit(t, i, "bearer", true)?;
    let k = run(t, j, char::is_whitespace);
    let e = run(t, k, |c| c.is_ascii_alphanumeric() || "._~+/=-".contains(c));
    (k > j && e - k >= 8).then_some((e, None))
}

const KEYWORDS: [&str; 31] = [
    "api_key",
    "api-key",
    "apikey",
    "access_key",
    "access-key",
    "accesskey",
    "account_key",
    "account-key",
    "accountkey",
    "private_key",
    "private-key",
    "privatekey",
    "access_token",
    "access-token",
    "accesstoken",
    "auth_token",
    "auth-token",
    "authtoken",
    "token",
    "password",
    "passwd",
    "pwd",
    "secret",
    "client_secret",
    "client-secret",
    "clientsecret",
    "connection_string",
    "connection-string",
    "connectionstring",
    "sig",
    "signature",
];

// (?i)\b(api[_-]?key|...|sig|signature)\s*[=:]\s*(?:"[^"]*"|'[^']*'|[^\s;&,"']+)
fn assignment(t: &[char], i: usize) -> Option<Hit> {
    // Not `edge`: DB_PASSWORD= and MY_API_KEY= are secrets too.
    let glued = prev(t, i).is_some_and(char::is_alphanumeric);
    KEYWORDS.iter().find_map(|k| {
        // Glued to a letter only the unambiguous words count: PGPASSWORD=, not design= for "sig".
        if glued && !matches!(*k, "password" | "passwd") {
            return None;
        }
        let j = lit(t, i, k, true)?;
        let v = run(t, j, char::is_whitespace);
        if !matches!(at(t, v), Some('=' | ':')) {
            return None;
        }
        let v = run(t, v + 1, char::is_whitespace);
        let e = match at(t, v)? {
            q @ ('"' | '\'') => v + 2 + t[v + 1..].iter().position(|&c| c == q)?,
            _ => run(t, v, |c| !c.is_whitespace() && !";&,\"'".contains(c)),
        };
        (e > v).then_some((e, Some((i, j))))
    })
}

// \bAIza[0-9A-Za-z_\-]{30,}
fn google_key(t: &[char], i: usize) -> Option<Hit> {
    let j = lit(t, i, "AIza", false).filter(|_| edge(t, i))?;
    let e = run(t, j, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (e - j >= 30).then_some((e, None))
}

// \b(?:sk|ghp|gho|ghs|xox[abprs]|AKIA|ASIA)[-_A-Za-z0-9]{16,}
fn vendor_token(t: &[char], i: usize) -> Option<Hit> {
    if !edge(t, i) {
        return None;
    }
    [
        "sk", "ghp", "gho", "ghs", "xoxa", "xoxb", "xoxp", "xoxr", "xoxs", "AKIA", "ASIA",
    ]
    .iter()
    .find_map(|p| {
        let j = lit(t, i, p, false)?;
        let e = run(t, j, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        (e - j >= 16).then_some((e, None))
    })
}

// \b[A-Za-z0-9]{5}(?:-[A-Za-z0-9]{5}){4}\b
fn product_key(t: &[char], i: usize) -> Option<Hit> {
    let e = groups(t, i, 5, 5, |c| c == '-', |c| c.is_ascii_alphanumeric())?;
    (edge(t, i) && edge(t, e)).then_some((e, None))
}

// \b\d{6}(?:-\d{6}){7}\b
fn recovery_key(t: &[char], i: usize) -> Option<Hit> {
    let e = groups(t, i, 8, 6, |c| c == '-', digit)?;
    (edge(t, i) && edge(t, e)).then_some((e, None))
}

// (?i)\bserial(?:\s*(?:number|no\.?))?\s*[:=]\s*[^\s,;|]+
fn serial(t: &[char], i: usize) -> Option<Hit> {
    let j = lit(t, i, "serial", true).filter(|_| edge(t, i))?;
    let w = run(t, j, char::is_whitespace);
    let mut tries = Vec::new();
    tries.extend(lit(t, w, "number", true));
    if let Some(e) = lit(t, w, "no", true) {
        if at(t, e) == Some('.') {
            tries.push(e + 1);
        }
        tries.push(e);
    }
    tries.push(j);
    tries.into_iter().find_map(|k| {
        let k = run(t, k, char::is_whitespace);
        if !matches!(at(t, k), Some(':' | '=')) {
            return None;
        }
        let k = run(t, k + 1, char::is_whitespace);
        let e = run(t, k, |c| !c.is_whitespace() && !",;|".contains(c));
        (e > k).then_some((e, None))
    })
}

// \b[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}\b
fn mac(t: &[char], i: usize) -> Option<Hit> {
    let e = groups(t, i, 6, 2, |c| c == ':' || c == '-', hex)?;
    (edge(t, i) && edge(t, e)).then_some((e, None))
}

// (?i)(USBSTOR#[^#\s]*#|USB\\VID_[0-9a-f]{4}&PID_[0-9a-f]{4}\\)[^#\\\s&]+
fn usb_serial(t: &[char], i: usize) -> Option<Hit> {
    let g = match lit(t, i, "usbstor#", true) {
        Some(j) => {
            let k = run(t, j, |c| c != '#' && !c.is_whitespace());
            (at(t, k) == Some('#')).then_some(k + 1)?
        }
        None => {
            let j = groups(t, lit(t, i, r"usb\vid_", true)?, 1, 4, |_| false, hex)?;
            let j = groups(t, lit(t, j, "&pid_", true)?, 1, 4, |_| false, hex)?;
            lit(t, j, "\\", false)?
        }
    };
    let e = run(t, g, |c| !c.is_whitespace() && !"#\\&".contains(c));
    (e > g).then_some((e, Some((i, g))))
}

// (?i)(?<![0-9a-f-])(?:0x[0-9a-f]{12}|(?=[0-9]*[a-f])[0-9a-f]{12})(?![0-9a-f-])
// A MAC as one hex number (DHCP events, Bluetooth ids); GUIDs keep their dashes.
fn hex_mac(t: &[char], i: usize) -> Option<Hit> {
    let hd = |c: char| hex(c) || c == '-';
    if prev(t, i).is_some_and(hd) {
        return None;
    }
    let (s, letter) = match lit(t, i, "0x", true) {
        Some(j) => (j, false),
        None => (i, true),
    };
    let e = s + 12;
    let h = t.get(s..e)?;
    (h.iter().all(|&c| hex(c))
        && (!letter || h.iter().any(|c| c.is_ascii_alphabetic()))
        && !at(t, e).is_some_and(hd))
    .then_some((e, None))
}

// \b[0-9A-Fa-f]{32,}\b
fn long_hex(t: &[char], i: usize) -> Option<Hit> {
    let e = run(t, i, hex);
    (e - i >= 32 && edge(t, i) && edge(t, e)).then_some((e, None))
}

// [A-Za-z0-9+/_\-]{40,}={0,2}
fn base64ish(t: &[char], i: usize) -> Option<Hit> {
    let e = run(t, i, |c| c.is_ascii_alphanumeric() || "+/_-".contains(c));
    let pad = t[e..].iter().take(2).take_while(|&&c| c == '=').count();
    (e - i >= 40).then_some((e + pad, None))
}

// (?<!(?i:version|ver)[:= ]{0,3})(?<![\w.])(?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(...)){3}(?![\w]|\.\d)
// (a version number is not an IP)
fn ipv4(t: &[char], i: usize) -> Option<Hit> {
    if prev(t, i).is_some_and(|c| word(c) || c == '.') {
        return None;
    }
    for k in 0..=3.min(i) {
        if k > 0 && !matches!(t[i - k], ':' | '=' | ' ') {
            break;
        }
        let head: String = t[i.saturating_sub(k + 7)..i - k]
            .iter()
            .collect::<String>()
            .to_lowercase();
        if head.ends_with("version") || head.ends_with("ver") {
            return None;
        }
    }
    octets(t, i, 0).map(|e| (e, None))
}
fn octets(t: &[char], i: usize, k: usize) -> Option<usize> {
    let d = |j| at(t, j).is_some_and(digit);
    let c = |j| at(t, j).unwrap_or('x');
    let mut lens = Vec::new();
    if c(i) == '2' && c(i + 1) == '5' && ('0'..='5').contains(&c(i + 2)) {
        lens.push(3);
    }
    if c(i) == '2' && ('0'..='4').contains(&c(i + 1)) && d(i + 2) {
        lens.push(3);
    }
    if c(i) == '1' && d(i + 1) {
        if d(i + 2) {
            lens.push(3);
        }
        lens.push(2);
    }
    if d(i) {
        if d(i + 1) {
            lens.push(2);
        }
        lens.push(1);
    }
    lens.into_iter().find_map(|n| {
        let e = i + n;
        if k == 3 {
            let after = at(t, e).is_some_and(word) || c(e) == '.' && d(e + 1);
            (!after).then_some(e)
        } else if c(e) == '.' {
            octets(t, e + 1, k + 1)
        } else {
            None
        }
    })
}

/// [0-9A-Fa-f]{1,4} when the hex run is no longer than that.
fn h4(t: &[char], j: usize) -> Option<usize> {
    let e = run(t, j, hex);
    (e > j && e - j <= 4).then_some(e)
}
fn v6_edge(c: Option<char>) -> bool {
    c.is_some_and(|c| word(c) || c == ':')
}

// (?<![\w:])(?:[0-9A-Fa-f]{1,4}:){7}[0-9A-Fa-f]{1,4}(?![\w:])
fn ipv6_full(t: &[char], i: usize) -> Option<Hit> {
    if v6_edge(prev(t, i)) {
        return None;
    }
    let mut j = i;
    for _ in 0..7 {
        j = h4(t, j)?;
        if at(t, j) != Some(':') {
            return None;
        }
        j += 1;
    }
    let e = h4(t, j)?;
    (!v6_edge(at(t, e))).then_some((e, None))
}

// (?<![\w:])(?:[0-9A-Fa-f]{1,4}:){1,6}:(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,5})?(?![\w:])
fn ipv6_short(t: &[char], i: usize) -> Option<Hit> {
    if v6_edge(prev(t, i)) {
        return None;
    }
    let (mut j, mut n) = (i, 0);
    while n < 6 {
        match h4(t, j) {
            Some(e) if at(t, e) == Some(':') => (j, n) = (e + 1, n + 1),
            _ => break,
        }
    }
    if n == 0 || at(t, j) != Some(':') {
        return None;
    }
    j += 1;
    if let Some(e) = h4(t, j) {
        j = e;
        for _ in 0..5 {
            match h4(t, j + 1) {
                Some(e) if at(t, j) == Some(':') => j = e,
                _ => break,
            }
        }
    }
    (!v6_edge(at(t, j))).then_some((j, None))
}

// (?i)(?<![\w])--?(api[_-]?key|token|password|passwd|secret)[=:\s]+(?:"[^"]*"|'[^']*'|\S+)
// A command-line flag: --token abc
fn flag(t: &[char], i: usize) -> Option<Hit> {
    if prev(t, i).is_some_and(word) || at(t, i) != Some('-') {
        return None;
    }
    let starts = if at(t, i + 1) == Some('-') {
        vec![i + 2, i + 1]
    } else {
        vec![i + 1]
    };
    starts.into_iter().find_map(|s| {
        [
            "api_key", "api-key", "apikey", "token", "password", "passwd", "secret",
        ]
        .iter()
        .find_map(|k| {
            let j = lit(t, s, k, true)?;
            let v = run(t, j, |c| c == '=' || c == ':' || c.is_whitespace());
            let quoted = match at(t, v)? {
                q @ ('"' | '\'') => t[v + 1..].iter().position(|&c| c == q).map(|p| v + 2 + p),
                _ => None,
            };
            let e = quoted.unwrap_or_else(|| run(t, v, |c| !c.is_whitespace()));
            (v > j && e > v).then_some((e, Some((s, j))))
        })
    })
}

// \bS-1-5-21-[\d-]+  (a Windows account SID)
fn sid(t: &[char], i: usize) -> Option<Hit> {
    let j = lit(t, i, "S-1-5-21-", false).filter(|_| edge(t, i))?;
    let e = run(t, j, |c| digit(c) || c == '-');
    (e > j).then_some((e, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_password_names_go() {
        for (text, secret) in [
            ("set DB_PASSWORD=hunter2 ok", "hunter2"),
            ("MY_API_KEY: abc123", "abc123"),
            ("APP_SECRET='two words'", "two words"),
        ] {
            let out = clean(text, &[]);
            assert!(!out.contains(secret), "leaked: {out}");
        }
        assert_eq!(clean("design=flat", &[]), "design=flat");
    }

    #[test]
    fn secrets_go() {
        let text = "key AIzaSyD4fakefakefakefakefakefakefake9Q mail jane.doe@example.com mac 00:1A:2B:3C:4D:5E ip 192.168.1.23 v6 fe80::1c2d:3e4f:5a6b:7c8d \
            pk ABCDE-12345-FGHIJ-67890-KLMNO bl 123456-234567-345678-456789-567890-678901-789012-890123 password=hunter2 \
            Authorization: Bearer abc.def-ghi123jkl hex 0123456789abcdef0123456789abcdef serial number: SN12345XYZ \
            flag --token abcDEF123456xyz sid S-1-5-21-1234567890-123456789-987654321-1001 groq gsk_fakefakefakefakefakefake \
            card 4111 1111 1111 1111 card2 5500-0000-0000-0004 api_key: \"s3cr3t value\"";
        let out = clean(text, &[]);
        for s in [
            "AIzaSy",
            "jane.doe",
            "00:1A:2B",
            "192.168.1.23",
            "fe80::",
            "ABCDE-12345",
            "123456-234567",
            "hunter2",
            "abc.def-ghi123jkl",
            "0123456789abcdef",
            "SN12345XYZ",
            "abcDEF123456xyz",
            "1234567890-123456789",
            "4111",
            "5500",
            "s3cr3t",
        ] {
            assert!(!out.contains(s), "leaked {s}: {out}");
        }
        assert!(
            out.contains("<card>") && out.contains("password=<secret>"),
            "{out}"
        );
    }

    #[test]
    fn window_titles_go() {
        let titles = [
            t(
                "Salary review 2027.docx - Word",
                &["WINWORD", "Microsoft Word"],
            ),
            t(
                "Chat | Pat Example | Microsoft Teams",
                &["ms-teams", "Microsoft Teams"],
            ),
            t("Calculator", &["CalculatorApp", "Calculator"]),
        ];
        let text = "Open: Salary review 2027.docx - Word; Pat Example messaged; Calculator and Word and Microsoft Teams in use; patexample.txt kept";
        let out = clean(text, &titles);
        for s in ["Salary review", "Pat Example"] {
            assert!(!out.contains(s), "leaked {s}: {out}");
        }
        for s in ["Calculator", "Word", "Microsoft Teams", "patexample.txt"] {
            assert!(out.contains(s), "lost {s}: {out}");
        }
    }

    fn t(text: &str, app: &[&str]) -> Title {
        Title {
            text: text.into(),
            app: app.iter().map(|a| (*a).into()).collect(),
        }
    }

    #[test]
    fn every_title_part_but_the_windows_own_app_name_goes() {
        let titles = [
            t("Artist - Song name", &["Spotify"]),
            t("Pat Example", &["WhatsApp"]),
            t("notes.txt - Notepad", &["notepad", "Notepad"]),
            t("Spotify", &["Spotify"]),
            t("Q9 · Jo • Edge", &[]),
        ];
        let out = clean(
            "Song name; Pat Example; Q9; Jo; Edge; Notepad; Spotify; notes",
            &titles,
        );
        for s in ["Song name", "Pat Example", "Q9", "Jo", "Edge", "notes"] {
            assert!(!out.contains(s), "leaked {s}: {out}");
        }
        for s in ["Notepad", "Spotify"] {
            assert!(out.contains(s), "lost {s}: {out}");
        }
    }

    /// Each leak the plan's checker found: what the window reads, what goes out.
    #[test]
    fn escaped_and_decorated_titles_go() {
        let json = |s: &str| serde_json::json!({ "question": s }).to_string();
        for (title, text) in [
            (
                "Re: \"the offer\" - Outlook",
                json("open Re: \"the offer\" now"),
            ),
            (r"Plan\Zed - App", json(r"open Plan\Zed now")),
            (
                "Zoë Quill - App",
                r#"{"q":"Zo\u00eb Quill and Zo\u00EB Quill"}"#.into(),
            ),
            ("Pat Example - App", json("line\nPat Example\tPat Example")),
            ("(3) Pat Example - Chat", "Pat Example wrote".into()),
            ("Pat Example (12) - Chat", "Pat Example wrote".into()),
            ("*draft.md - App", "draft.md and draft".into()),
            ("● main.rs - App", "main.rs open".into()),
            ("main.rs ● - App", "main.rs open".into()),
            ("@friend - Discord", "friend wrote".into()),
            ("#secret-room - Discord", "secret-room".into()),
            ("Tax form and 3 more pages - Edge", "Tax form".into()),
            ("Salary review.docx - Word", "Salary review".into()),
            ("Pat Example - ", "Pat Example wrote".into()),
            ("Pat\u{200e} Example - App", "Pat\u{200e} Example".into()),
        ] {
            let out = clean(&text, &[t(title, &[])]);
            for s in [
                "offer", "Zed", "Quill", "Pat", "draft", "main", "friend", "secret", "Tax",
                "Salary",
            ] {
                assert!(!out.contains(s), "{title:?} leaked {s}: {out}");
            }
        }
    }

    #[test]
    fn no_title_piece_of_two_or_more_characters_survives() {
        let samples = [
            ("Inbox - jo@ex.am - Outlook", "Microsoft Outlook"),
            ("Ab - Cd | Ef — Gh – Ij · Kl • Mn", ""),
            ("Holiday \"clips\" - File Explorer", "Windows Explorer"),
            ("Песня - Spotify", "Spotify"),
            ("general | Team Rocket | Microsoft Teams", "Microsoft Teams"),
        ];
        for (title, app) in samples {
            let titles = [t(title, &[app])];
            let pieces: Vec<&str> = std::iter::once(title)
                .chain(title.split(['-', '|', '—', '–', '·', '•']))
                .map(str::trim)
                .filter(|p| {
                    let own = [app, app.trim_start_matches("Microsoft ")];
                    p.chars().count() >= 2 && !own.iter().any(|a| p.eq_ignore_ascii_case(a))
                })
                .collect();
            for piece in &pieces {
                let quoted = serde_json::json!(piece).to_string();
                let out = clean(&format!("see {piece}, then {quoted}."), &titles);
                for p in &pieces {
                    let low = out.replace("<window ", "<").to_lowercase();
                    assert!(!low.contains(&p.to_lowercase()), "{title:?}: {p} in {out}");
                }
            }
        }
    }

    #[test]
    fn overlapping_titles_are_masked_whole() {
        let titles = [t("Pat Example", &[]), t("Example Salary Plan", &[])];
        assert_eq!(
            clean("open Pat Example Salary Plan now", &titles),
            "open <window 1> now"
        );
    }
    #[test]
    fn masked_windows_are_numbered_and_restored() {
        let titles = [
            t("Budget 2027.xlsx - Excel", &["EXCEL", "Microsoft Excel"]),
            t("Videos - File Explorer", &["explorer", "File Explorer"]),
        ];
        let mut w = Vec::new();
        let out = mask(
            "Videos holds 9 GB; Budget 2027.xlsx open; Videos again",
            &titles,
            &mut w,
        );
        assert_eq!(
            out,
            "<window 1> holds 9 GB; <window 2> open; <window 1> again"
        );
        assert_eq!(
            restore(&out, &w),
            "Videos holds 9 GB; Budget 2027.xlsx open; Videos again"
        );
        // Made-up or bare tokens and repeated secrets never show raw; other angle text stays.
        assert_eq!(
            restore("<window> <window 9> < WINDOW 2 > <ip> a <b> 1 < 2", &w),
            "an open window an open window Budget 2027.xlsx (hidden) a <b> 1 < 2"
        );
        // An escaped match is put back unescaped.
        let mut w = Vec::new();
        mask(r#"{"q":"a \"b\" c"}"#, &[t("a \"b\" c - App", &[])], &mut w);
        assert_eq!(w, ["a \"b\" c"]);
    }

    #[test]
    fn allowed_data_stays() {
        let keep = "Account janedoe on JANE-LAPTOP, Wi-Fi CoffeeShop-Guest, Bluetooth Pat's AirPods, \
            C:\\Users\\janedoe\\Downloads\\setup.exe 512 MB 2026-12-19 10:42, Chrome 3 h, Steam at startup, \
            ASUS ROG Zephyrus G14, NVIDIA driver 566.36, Windows 11 24H2 build 26100.2605, London (UTC+00:00), \
            version: 1.0.1.2, unplugged 08:10, played 2 h, tokens are fine";
        assert_eq!(clean(keep, &[]), keep);
    }

    #[test]
    fn keys_are_key_shaped() {
        assert!(looks_like_key("AIzaSyD4fakefakefakefakefakefakefake9Q"));
        assert!(looks_like_key("sk-or-v1-fakefakefakefakefake"));
        assert!(!looks_like_key("fake key with spaces and more"));
        assert!(!looks_like_key("short"));
        assert!(!looks_like_key("fakefakefakefakefake\r\nX-Evil: 1"));
    }
}
