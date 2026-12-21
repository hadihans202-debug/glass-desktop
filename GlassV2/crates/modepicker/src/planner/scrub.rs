//! Masks personal data in every text before it leaves the PC (V1 `Scrub`). V1's regexes are
//! hand-written matchers here (no regex crate); each keeps its V1 pattern in a comment.
use std::sync::Mutex;

static LEARNED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Names to mask wherever they appear (3+ characters; shorter ones would hit ordinary words).
pub fn learn<S: AsRef<str>>(names: &[S]) {
    let mut learned = LEARNED.lock().unwrap_or_else(|e| e.into_inner());
    for n in names {
        let n = n.as_ref().trim();
        // Not generic profile names like "Network 2": they would mask every "network" in event text.
        if n.chars().count() >= 3 && !learned.iter().any(|l| l == n) && !generic(n) {
            learned.push(n.to_owned());
        }
    }
}

// ^(?i:network|unidentified network|ethernet|wi-?fi)(?:\s*\d+)?$
fn generic(n: &str) -> bool {
    let l = n.to_lowercase();
    [
        "unidentified network",
        "network",
        "ethernet",
        "wi-fi",
        "wifi",
    ]
    .iter()
    .find_map(|p| l.strip_prefix(p))
    .is_some_and(|r| r.trim_start().chars().all(|c| c.is_ascii_digit()))
}

/// Learns this PC's account, display, Bluetooth and Wi-Fi names (V1 `LearnThisPc`).
pub fn learn_this_pc() {
    learn(&env_names());
    learn(&super::sys::display_names());
    learn(&super::sys::bluetooth_names());
    learn(&super::sys::wifi_names());
}

fn env_names() -> Vec<String> {
    ["USERNAME", "COMPUTERNAME"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .collect()
}

/// Every outgoing text goes through this.
pub fn clean(text: &str) -> String {
    let mut names = env_names();
    names.extend(
        LEARNED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned(),
    );
    clean_with(text, &names)
}

const SHARED_PROFILES: [&str; 4] = ["Public", "Default", "Default User", "All Users"];

pub fn clean_with<S: AsRef<str>>(text: &str, names: &[S]) -> String {
    // Known names first (a name with spaces is gone before the path rule looks), longest first.
    let mut known: Vec<Vec<char>> = names
        .iter()
        .map(|n| n.as_ref().trim())
        .filter(|n| n.chars().count() >= 3)
        .map(|n| n.chars().collect())
        .collect();
    known.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let mut t: Vec<char> = text.chars().collect();
    for n in &known {
        t = sub(
            &t,
            |t, i| name_at(t, i, n).map(|e| (e, None)),
            |_, _| "<name>".into(),
        );
    }
    // C:\Users\<name>\... becomes %USERPROFILE%, so the path stays useful.
    t = sub(&t, user_path, |m, g| {
        let g: String = g.iter().collect();
        if SHARED_PROFILES.contains(&g.trim()) {
            m.iter().collect()
        } else {
            "%USERPROFILE%".into()
        }
    });
    t = sub(&t, email, |_, _| "<email>".into());
    for (rule, token) in SECRETS {
        t = sub(&t, rule, |_, g| {
            token.replace("$1", &g.iter().collect::<String>())
        });
    }
    t.into_iter().collect()
}

/// V1 `Gemini.LooksLikeKey`: ^[A-Za-z0-9_.\-]{20,200}$ (newer keys start "AQ." and have dots).
pub fn looks_like_key(s: &str) -> bool {
    (20..=200).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// End of the match and the span of group 1.
type Hit = (usize, Option<(usize, usize)>);
type Rule = fn(&[char], usize) -> Option<Hit>;

/// Leftmost, non-overlapping replace, like Regex.Replace (lookbehinds see the input text).
fn sub(
    t: &[char],
    at: impl Fn(&[char], usize) -> Option<Hit>,
    rep: impl Fn(&[char], &[char]) -> String,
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

const SECRETS: [(Rule, &str); 17] = [
    (bearer, "Bearer <secret>"),
    (assignment, "$1=<secret>"),
    (google_key, "<secret>"),
    (vendor_token, "<secret>"),
    (product_key, "<product key>"),
    (recovery_key, "<recovery key>"),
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

// (?:\\\\\?\\)?[A-Za-z]:[\\/]+Users[\\/]+(?:<name>|([^\\/<>|:*?"\r\n]{1,64})(?=[\\/])|([^\\/\s<>|:*?"']+))  (?i)
fn user_path(t: &[char], i: usize) -> Option<Hit> {
    let sep = |c: char| c == '\\' || c == '/';
    let j = lit(t, i, r"\\?\", false).unwrap_or(i);
    if !at(t, j)?.is_ascii_alphabetic() || at(t, j + 1)? != ':' {
        return None;
    }
    let k = run(t, j + 2, sep);
    let j = lit(t, k, "users", true).filter(|_| k > j + 2)?;
    let k = run(t, j, sep);
    if k == j {
        return None;
    }
    if let Some(e) = lit(t, k, "<name>", true) {
        return Some((e, None));
    }
    let e = run(t, k, |c| {
        !matches!(
            c,
            '\\' | '/' | '<' | '>' | '|' | ':' | '*' | '?' | '"' | '\r' | '\n'
        )
    });
    if e > k && e - k <= 64 && at(t, e).is_some_and(sep) {
        return Some((e, Some((k, e))));
    }
    let e = run(t, k, |c| {
        !c.is_whitespace()
            && !matches!(
                c,
                '\\' | '/' | '<' | '>' | '|' | ':' | '*' | '?' | '"' | '\''
            )
    });
    (e > k).then_some((e, Some((k, e))))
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
    if !edge(t, i) {
        return None;
    }
    KEYWORDS.iter().find_map(|k| {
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

// (?<!(?i:version|ver)[:= ]{0,3})(?<![\w.])(?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(â€¦)){3}(?![\w]|\.\d)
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

    // V1 Scrub.Check, case for case (the registry SSID is passed as a name: tests write no registry).
    #[test]
    fn v1_self_check() {
        let secrets = [
            "AIzaSyD4fakefakefakefakefakefakefake9Q",
            "jane.doe@example.com",
            "00:1A:2B:3C:4D:5E",
            "192.168.1.23",
            "fe80::1c2d:3e4f:5a6b:7c8d",
            "ABCDE-12345-FGHIJ-67890-KLMNO",
            "123456-234567-345678-456789-567890-678901-789012-890123",
            "janedoe",
            "CoffeeShop-Guest",
            "hunter2",
            "abc.def-ghi123jkl",
            "0123456789abcdef0123456789abcdef",
            "SN12345XYZ",
            "3C7C3F123456",
            "4C530000010530116105",
            "A0B1C2D3E4F5",
            "Pat Example",
            "Pat's AirPods",
        ];
        let text = "key AIzaSyD4fakefakefakefakefakefakefake9Q mail jane.doe@example.com mac 00:1A:2B:3C:4D:5E ip 192.168.1.23 v6 fe80::1c2d:3e4f:5a6b:7c8d \
            pk ABCDE-12345-FGHIJ-67890-KLMNO bl 123456-234567-345678-456789-567890-678901-789012-890123 path C:\\Users\\janedoe\\AppData\\Local\\x.log \
            wifi CoffeeShop-Guest password=hunter2 Authorization: Bearer abc.def-ghi123jkl hex 0123456789abcdef0123456789abcdef serial number: SN12345XYZ \
            dhcp network address 0x3C7C3F123456 usb USBSTOR#Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00#4C530000010530116105&0#{53f56307-b6bf-11d0-94f2-00a0c91efb8b} bt BTHENUM\\Dev_A0B1C2D3E4F5\\7&2a&0&BluetoothDevice_A0B1C2D3E4F5 who Pat Example uses Pat's AirPods \
            spaced C:\\Users\\John Smith\\Documents\\a.txt unlearned C:\\Users\\Mary Jones\\Desktop\\b.txt flag --token abcDEF123456xyz sid S-1-5-21-1234567890-123456789-987654321-1001 net Fake Registry SSID";
        let names = [
            "janedoe",
            "CoffeeShop-Guest",
            "John Smith",
            "Pat Example",
            "Pat's AirPods",
            "Fake Registry SSID",
        ];
        let out = clean_with(text, &names).to_lowercase();
        let leaks = [
            "John Smith",
            "Mary Jones",
            "abcDEF123456xyz",
            "1234567890-123456789",
            "Fake Registry SSID",
        ];
        for s in secrets.iter().chain(&leaks) {
            assert!(!out.contains(&s.to_lowercase()), "leaked {s}: {out}");
        }
        let out = clean_with(text, &names);
        assert!(
            out.contains("%USERPROFILE%\\AppData\\Local\\x.log"),
            "{out}"
        );
        assert!(
            out.contains("{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"),
            "GUID changed"
        );
        assert!(out.contains("password=<secret>") && out.contains("token <secret>"));

        learn(&["Network", "Network 2"]);
        assert_eq!(clean("Network adapter ok"), "Network adapter ok");
        let normal = "The driver \\Driver\\WudfRd failed to load for the device ROOT\\SAMPLE\\0000 (C:\\Windows\\System32\\drivers\\x.sys) v32.0.16.2147 version: 1.0.1.2 error 0x80070005 at 12:34:56 in C:\\Users\\Public\\Documents";
        assert_eq!(clean_with(normal, &["janedoe"]), normal);

        assert!(looks_like_key("AIzaSyD4fakefakefakefakefakefakefake9Q"));
        assert!(looks_like_key(
            "AQ.Ab8fakefakefakefakefake-fakefakefakefake"
        ));
        assert!(!looks_like_key("two words here that are long"));
        assert!(!looks_like_key("short"));
    }

    // Owner rule: each kind on its own, so one rule can't hide another's miss.
    #[test]
    fn each_kind_alone() {
        for (input, gone) in [
            ("x api_key: \"s3cr3t value\" y", "s3cr3t"),
            ("pwd='a b c'", "a b c"),
            ("Bearer abcdefgh12345", "abcdefgh12345"),
            ("ghp_abcdefghijklmnop1234", "abcdefghijklmnop"),
            ("AKIAABCDEFGHIJKLMNOP", "ABCDEFGHIJKLMNOP"),
            ("SerialNo. = X1Y2Z3", "X1Y2Z3"),
            ("USB\\VID_046D&PID_C52B\\ABC123456", "ABC123456"),
            ("10.0.0.255", "10.0.0.255"),
            ("2001:db8:0:0:0:0:2:1", "2001:db8"),
            ("C:/Users/someone/x", "someone"),
            ("\\\\?\\C:\\Users\\someone\\x", "someone"),
            ("mail bob+x@mail.example.org.", "bob"),
            ("--password=\"p w\"", "p w"),
        ] {
            let out = clean_with(input, &[] as &[&str]);
            assert!(!out.contains(gone), "{input} -> {out}");
        }
        for keep in [
            "ver 1.2.3.4",
            "1.2.3.4.5 is a version",
            "300.1.1.1",
            "ok 12:34",
            "tokens are fine",
        ] {
            assert_eq!(clean_with(keep, &[] as &[&str]), keep);
        }
    }
}
