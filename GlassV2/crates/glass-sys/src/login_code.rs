//! "Copy 482913": the one-time code in a message Glass already shows, and its way to the
//! clipboard. The code is looked for each time the message is drawn; it is never logged, stored
//! or sent.
use windows::{
    Win32::{
        Foundation::*,
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
    },
    core::{Result, w},
};

/// Words that say a code is near. The first ones may be further away, also on another line.
const KEYS: [&str; 17] = [
    "code",
    "otp",
    "passcode",
    "pin",
    "2fa",
    "one-time password",
    "one time password",
    "verification",
    "verify",
    "sign in",
    "sign-in",
    "signin",
    "sign into",
    "log in",
    "login",
    "log into",
    "one-time",
];
const STRONG: usize = 8;
const FAR: usize = 60;
const NEAR: usize = 30;
/// "zip code", "error code": another kind of code. And "code review".
const OTHER_BEFORE: &[&str] = &[
    "zip",
    "postal",
    "post",
    "area",
    "country",
    "error",
    "exit",
    "status",
    "source",
    "promo",
    "promotion",
    "promotional",
    "discount",
    "coupon",
    "voucher",
    "gift",
    "offer",
    "referral",
    "invite",
    "dress",
    "qr",
    "bar",
    "sort",
    "branch",
    "product",
    "item",
    "tracking",
    "booking",
    "reference",
    "bank",
    "swift",
];
const OTHER_AFTER: &[&str] = &[
    "review", "reviews", "change", "changes", "freeze", "base", "editor",
];
/// A number right after one of these is that thing's own.
const OWNED_BEFORE: &[&str] = &[
    "order",
    "invoice",
    "tracking",
    "parcel",
    "package",
    "shipment",
    "ref",
    "reference",
    "case",
    "ticket",
    "account",
    "acct",
    "card",
    "ending",
    "call",
    "phone",
    "tel",
    "mobile",
    "fax",
    "to",
    "from",
    "build",
    "room",
    "flight",
    "version",
    "bus",
    "train",
    "gate",
    "ext",
    "extension",
    "page",
    "issue",
    "bug",
    "commit",
    "error",
    "policy",
    "booking",
    "customer",
    "member",
    "total",
    "amount",
    "balance",
    "paid",
    "pay",
    "usd",
    "eur",
    "gbp",
    "rs",
    "inr",
    "pkr",
    "aed",
    "rm",
    "myr",
    "since",
    "year",
    "zip",
    "postcode",
    "payment",
    "purchase",
    "transaction",
    "wire",
    "spent",
    "transfer",
    "appointment",
    "dial",
    "port",
];
/// A number after a currency is money. ("try" is left out: it is a word.)
const CURRENCIES: &str = "usd eur gbp sar aed chf jpy cny inr pkr cad aud nzd qar kwd bhd omr jod \
    egp sek nok dkk pln czk huf rub brl mxn zar hkd sgd thb idr php vnd myr krw ils ngn kes";
/// Words between that thing and its number: "order no. 48213", "ending in 4821".
const LINKS: &[&str] = &[
    "no", "nr", "number", "num", "id", "in", "is", "at", "with", "us", "on", "of",
];
/// A number of these is a count or a price.
const COUNTED: &[&str] = &[
    "points",
    "point",
    "steps",
    "views",
    "followers",
    "km",
    "miles",
    "kg",
    "g",
    "kcal",
    "mb",
    "gb",
    "kb",
    "people",
    "items",
    "files",
    "lines",
    "users",
    "reviews",
    "minutes",
    "min",
    "mins",
    "hours",
    "days",
    "seconds",
    "usd",
    "eur",
    "gbp",
    "rs",
    "inr",
    "pkr",
    "aed",
    "rm",
    "myr",
    "dollars",
    "euros",
    "pounds",
];

struct Number {
    from: usize,
    to: usize,
    digits: String,
}
/// The code in `text`, digits only; of several numbers the one next to its word.
pub fn find(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .map(|c| match c {
            '\u{a0}' | '\u{202f}' => ' ',
            '\u{2010}'..='\u{2014}' => '-',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    let keys = keys(&text);
    numbers(&text)
        .into_iter()
        .filter_map(|n| {
            let near = keys.iter().filter_map(|k| distance(&text, &n, *k)).min()?;
            // "… code is 482913", "… code: 482913" and "OTP 482913" beat a number that only
            // stands nearer, six digits beat four. Only a strong code word before it, in its
            // sentence, counts: "Price is 4500" joins nothing.
            let lead = text[..n.from].trim_end();
            let is = lead.ends_with(':') || before(lead).next() == Some("is");
            let joined = keys.iter().filter(|k| k.2 && k.1 <= n.from).any(|k| {
                let gap = &text[k.1..n.from];
                let word = |c: char| c.is_alphanumeric();
                !gap.contains(word) || is && ![". ", "! ", "? "].iter().any(|e| gap.contains(e))
            });
            Some(((!joined, n.digits.len() < 6, near), n.digits))
        })
        .min_by_key(|n| n.0)
        .map(|n| n.1)
}
/// The words before a place, the nearest first (of its own line and sentence).
fn before(text: &str) -> impl Iterator<Item = &str> {
    let from = text.rfind(['\n', ';']).map_or(0, |i| i + 1);
    text[from..]
        .rsplit(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}
fn after(text: &str) -> &str {
    text.trim_start_matches([' ', '-'])
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
}
/// Where the code words stand, and whether each is a strong one.
fn keys(text: &str) -> Vec<(usize, usize, bool)> {
    let letter = |c: char| c.is_alphanumeric();
    let mut out = vec![];
    for (i, key) in KEYS.iter().enumerate() {
        for (at, _) in text.match_indices(key) {
            let end = at + key.len();
            let rest = text[end..].strip_prefix('s').unwrap_or(&text[end..]);
            let whole = !text[..at].ends_with(letter) && !rest.starts_with(letter);
            let other = i == 0
                && (before(&text[..at])
                    .next()
                    .is_some_and(|w| OTHER_BEFORE.contains(&w))
                    || OTHER_AFTER.contains(&after(&text[end..])));
            if whole && !other {
                out.push((at, end, i < STRONG));
            }
        }
    }
    out
}
/// How far number and word are apart; None: too far, or in different sentences.
fn distance(text: &str, n: &Number, (from, to, strong): (usize, usize, bool)) -> Option<usize> {
    let gap = if to <= n.from {
        &text[to..n.from]
    } else {
        text.get(n.to..from)?
    };
    let len = gap.chars().count();
    let ends = [". ", "! ", "? "];
    // "Here is your code. 482913": nothing else stands between them.
    let last = ends.iter().filter_map(|e| gap.rfind(e)).max();
    let apart = last.is_some_and(|i| {
        let part = if to <= n.from { &gap[i..] } else { &gap[..i] };
        part.contains(char::is_alphanumeric)
    });
    let far = if strong { FAR } else { NEAR };
    let line = !strong && gap.contains('\n');
    (len <= far && !apart && !line).then_some(len)
}
/// Every number that has the shape of a code and no other meaning beside it.
fn numbers(text: &str) -> Vec<Number> {
    let mut out = vec![];
    let digit = |c: char| c.is_ascii_digit();
    let mut at = 0;
    while let Some(i) = text[at..].find(digit) {
        let from = at + i;
        // Groups joined by one space or dash are one number: phones and dates are longer chains.
        let (mut to, mut groups) = (from, vec![]);
        loop {
            let len = text[to..].find(|c| !digit(c)).unwrap_or(text.len() - to);
            groups.push(&text[to..to + len]);
            to += len;
            let next = text[to..].strip_prefix([' ', '-']);
            if !next.is_some_and(|r| r.starts_with(digit)) {
                break;
            }
            to += 1;
        }
        at = to;
        let shape: Vec<_> = groups.iter().map(|g| g.len()).collect();
        let fits = matches!(shape[..], [4..=8] | [3, 3] | [4, 4]);
        if fits
            && !groups.iter().all(|g| year(g))
            && !date(&groups.concat())
            && alone(text, from, to)
        {
            out.push(Number {
                from,
                to,
                digits: groups.concat(),
            });
        }
    }
    out
}
fn year(g: &str) -> bool {
    g.len() == 4 && (g.starts_with("19") || g.starts_with("20"))
}
/// 20261225 or 25122026.
fn date(d: &str) -> bool {
    let n = |r: std::ops::Range<usize>| d[r].parse::<u32>().unwrap_or(0);
    let day = |a, b| (1..=31).contains(&a) && (1..=12).contains(&b);
    d.len() == 8
        && (year(&d[..4]) && day(n(6..8), n(4..6))
            || year(&d[4..]) && (day(n(0..2), n(2..4)) || day(n(2..4), n(0..2))))
}
/// Nothing beside it makes it a part of a word, link, time or decimal, a price or another
/// thing's number.
fn alone(text: &str, from: usize, to: usize) -> bool {
    let (left, right) = (&text[..from], &text[to..]);
    // "g-482913": the sender's letter before its code.
    let mut lead = left.strip_suffix('-').unwrap_or(left);
    if lead.len() != left.len() {
        let word = lead.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        if lead.len() - word.len() > 2 {
            return false;
        }
        lead = word;
    }
    let money = |c: char| "$€£¥₹₩₺".contains(c);
    let glued = |c: char| c.is_alphanumeric() || "+#/=@.,:_*'".contains(c) || money(c);
    if lead.ends_with(|c| glued(c) && c != ':' && c != '*') || lead.trim_end().ends_with(money) {
        return false;
    }
    // (A time or a ratio: "12:3456".)
    if lead
        .strip_suffix(':')
        .is_some_and(|l| l.ends_with(|c: char| c.is_ascii_digit()))
    {
        return false;
    }
    let mut next = right.chars();
    match (next.next(), next.next()) {
        (Some('.' | ',' | ':'), Some(c)) if c.is_alphanumeric() => return false,
        (Some('-' | '/' | '%' | '@' | '_' | '=' | '&' | '+'), _) => return false,
        (Some(c), _) if c.is_alphanumeric() || money(c) => return false,
        _ => {}
    }
    if right.trim_start().starts_with(money) || COUNTED.contains(&after(right)) {
        return false;
    }
    // In the same sentence only: "Call us. 482913 is your code".
    let sentence = [". ", "! ", "? "].iter().filter_map(|e| lead.rfind(e));
    // (Not the full stop of "no. 48213".)
    let start = sentence
        .filter(|i| !lead[..*i].ends_with("no") && !lead[..*i].ends_with("nr"))
        .max()
        .map_or(0, |i| i + 2);
    let mut words = before(&lead[start..]);
    let money_or_time = before(&lead[start..]).next().is_some_and(|w| {
        CURRENCIES.split_whitespace().any(|c| c == w)
            // "at 1430" is a time of day.
            || (w == "at" && clock(&text[from..to]))
    });
    if money_or_time {
        return false;
    }
    let owner = words.find(|w| !LINKS.contains(w));
    // "… to sign in to your account: 482913".
    let colon = lead.trim_end().ends_with(':');
    let named = [
        "account",
        "phone",
        "mobile",
        "payment",
        "purchase",
        "transaction",
        "transfer",
    ];
    !owner.is_some_and(|w| OWNED_BEFORE.contains(&w) && !(colon && named.contains(&w)))
}
fn clock(d: &str) -> bool {
    d.len() == 4 && d.parse().is_ok_and(|n: u32| n / 100 < 24 && n % 100 < 60)
}

/// Everything for one visit to the clipboard, the flags before the code: out of the clipboard
/// history, of the cloud clipboard and of clipboard managers.
fn contents(code: &str) -> [(u32, Vec<u8>); 4] {
    // SAFETY: the three names are terminated literals.
    let [monitor, history, cloud] = unsafe {
        [
            RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
            RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
            RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
        ]
    };
    let words = code.encode_utf16().chain([0]).flat_map(u16::to_le_bytes);
    [
        (monitor, vec![1]),
        (history, vec![0; 4]),
        (cloud, vec![0; 4]),
        (CF_UNICODETEXT.0.into(), words.collect()),
    ]
}
/// Puts the code on the clipboard; false when another program holds it.
pub fn copy(code: &str) -> bool {
    // Tests never touch the owner's clipboard.
    !cfg!(test) && put(&contents(code)).is_ok()
}
// shortcut: file_tools::ocr has the same loop in private; share it when that file is free.
fn put(contents: &[(u32, Vec<u8>)]) -> Result<()> {
    // SAFETY: the clipboard is opened and closed here, on one thread. Each block goes to the
    // clipboard on success and is freed here otherwise; the copy stays inside the block's size.
    unsafe {
        let mut tries = 0;
        while let Err(e) = OpenClipboard(None) {
            tries += 1;
            if tries == 10 {
                return Err(e);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let result = EmptyClipboard().and_then(|()| {
            for (format, bytes) in contents {
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let to = GlobalLock(block).cast::<u8>();
                let set = if to.is_null() || *format == 0 {
                    Err(E_FAIL.into())
                } else {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                    let _ = GlobalUnlock(block);
                    SetClipboardData(*format, Some(HANDLE(block.0)))
                };
                // An error stops here: the code never goes without the flags before it.
                if let Err(e) = set {
                    let _ = GlobalFree(Some(block));
                    return Err(e);
                }
            }
            Ok(())
        });
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_messages_give_their_code() {
        for (text, code) in [
            ("Your verification code is 482913", "482913"),
            ("482913 is your Acme verification code.", "482913"),
            ("G-482913 is your Google verification code.", "482913"),
            ("FB-48291 is your confirmation code", "48291"),
            ("Your code: 4821", "4821"),
            ("Your code:4821", "4821"),
            ("OTP 90210344. Do not share it.", "90210344"),
            ("Use 123-456 to sign in", "123456"),
            ("Use 123 456 to verify your number", "123456"),
            ("Your one-time password is 1234 5678", "12345678"),
            ("Passcode - 55512", "55512"),
            ("Your PIN is 0042", "0042"),
            ("Acme\nYour login code\n771204", "771204"),
            (
                "Acme verification code\nHi Sam, here it is: 482913",
                "482913",
            ),
            ("Here is your code. 482913", "482913"),
            (
                "Enter this code to sign in to your account: 482913",
                "482913",
            ),
            (
                "Your Acme code is 482913. It expires in 10 minutes.",
                "482913",
            ),
            ("Your 2FA code is 482913!", "482913"),
            ("Your codes: 482913", "482913"),
            ("Your code is 123456.\n\n@bank.example #123456", "123456"),
            ("Your code is\u{a0}482\u{2011}913", "482913"),
            ("482913 to log in to Acme", "482913"),
        ] {
            assert_eq!(find(text).as_deref(), Some(code), "{text}");
        }
    }
    #[test]
    fn amounts_and_times_are_not_the_code() {
        for (text, code) in [
            (
                "OTP for your transaction of SAR 2500 is 482913",
                Some("482913"),
            ),
            (
                "Your one-time password for the purchase of 4500 at Noon is 771203",
                Some("771203"),
            ),
            ("Please verify your payment of 1250 to Amazon", None),
            ("Verify the wire of CHF 5000", None),
            ("New sign in on Pixel 8 Pro at 1430", None),
            ("Dentist appointment 1530, log in to confirm", None),
            ("Dial 1234 to verify", None),
            ("Verify 2500 riyals, code is 482913", Some("482913")),
        ] {
            assert_eq!(find(text).as_deref(), code, "{text}");
        }
    }
    #[test]
    fn look_alikes_give_none() {
        for text in [
            "",
            "482913",
            "Lunch at 1230?",
            // Phones.
            "Verification: call 91234567",
            "Verify your number +4915123456",
            "Your code will come from 555-123-4567",
            "Your code will come from (555) 123-4567",
            "Reply STOP to 28849 to stop these code messages",
            // Dates and years.
            "New sign in on 2026-12-25",
            "New sign in 25/12/2026",
            "Login on 20261225",
            "Your login of 25122026",
            "Your code expires in 2027",
            "Sign in 2019-2024",
            // Money.
            "Verify the payment of $4821",
            "Verify the payment of $ 4821",
            "Verify your payment: 4821 USD",
            "Verify your payment: EUR 4821",
            "Verify: 4821.50 was paid",
            "Verify: 1,482,913 was paid",
            "Verify 4821€",
            // Orders, parcels, cards, other codes.
            "Sign in to see order 48213",
            "Sign in to see order no. 48213",
            "Sign in: order #48213 shipped",
            "Verify tracking number 48213344",
            "Verify the card ending in 4821",
            "Error code 5012",
            "Your promo code 48213 is here",
            "Zip code 90210",
            "Postcode 90210",
            "Barcode 48213344",
            "Code review: build 48213 passed",
            "The code is merged. Meeting moved to 4512",
            // Parts of words, links and longer numbers.
            "Your code is AB48213",
            "Your code: https://x.example/482913",
            "https://x.example/?code=482913",
            "Your code is 123",
            "Your code is 123456789",
            "Login from 10.2048.1.1",
            "Your code gives 5000 points",
            "Encode 48213",
            "Pinned 48213",
            // Too far away.
            "Your code was not used, so somebody else may have asked for it by mistake; 48213",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }
    #[test]
    fn of_several_numbers_the_one_next_to_the_word() {
        for (text, code) in [
            ("Order 48213: your code is 5521", "5521"),
            ("Your code for order 48213 is 5521", "5521"),
            ("Pay $1299 with code 771204", "771204"),
            (
                "Ref 99887766. Your verification code is 482913. Call 5551234",
                "482913",
            ),
            ("7781 people wait. The OTP is 3321", "3321"),
            ("Flight at 1430, gate 2201, passcode 908172", "908172"),
            ("Price is 4500. Use code 482913 to sign in", "482913"),
            ("Fare: 4500. Use OTP 482913", "482913"),
            ("Your user ID: 48213344, OTP 5521", "5521"),
            ("Login time: 1430, code 482913", "482913"),
        ] {
            assert_eq!(find(text).as_deref(), Some(code), "{text}");
        }
    }
    #[test]
    fn any_text_is_read_without_a_panic() {
        for text in [
            "é1234 code ü5678é",
            "code\u{1f600}4821\u{1f600}",
            "code -4821-",
            "4821:code",
        ] {
            let _ = find(text);
        }
        let long = "code 12 34 ".repeat(4000);
        assert_eq!(find(&long), None);
    }
    #[test]
    fn the_code_goes_out_of_history_and_cloud_and_never_from_a_test() {
        let all = contents("0042");
        // SAFETY: the names are terminated literals.
        let format = |name| unsafe { RegisterClipboardFormatW(name) };
        assert_eq!(
            [all[0].0, all[1].0, all[2].0],
            [
                format(w!("ExcludeClipboardContentFromMonitorProcessing")),
                format(w!("CanIncludeInClipboardHistory")),
                format(w!("CanUploadToCloudClipboard")),
            ]
        );
        assert!(all.iter().all(|c| c.0 != 0));
        assert_eq!((&all[1].1, &all[2].1), (&vec![0; 4], &vec![0; 4]));
        // The text comes last: never on the clipboard without its flags.
        assert_eq!(all[3].0, u32::from(CF_UNICODETEXT.0));
        assert_eq!(all[3].1, [48, 0, 48, 0, 52, 0, 50, 0, 0, 0]);
        assert!(!copy("0042"));
    }
}
