//! Masks personal data in every text before it leaves the PC (V1 `Scrub`): the names and user
//! folders here, then `ai::gate::clean` for everything secret.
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
    // Secrets, keys, card numbers and addresses: the one set of matchers, the AI gate's.
    ::ai::gate::clean(&t.into_iter().collect::<String>(), &[])
}

/// V1 `Gemini.LooksLikeKey`.
pub use ::ai::gate::looks_like_key;

/// End of the match and the span of group 1.
type Hit = (usize, Option<(usize, usize)>);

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

fn at(t: &[char], i: usize) -> Option<char> {
    t.get(i).copied()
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

    #[test]
    fn a_card_number_is_masked_on_the_system_check_path() {
        let out = clean("paid with 4111 1111 1111 1111 today");
        assert_eq!(out, "paid with <card> today");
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
