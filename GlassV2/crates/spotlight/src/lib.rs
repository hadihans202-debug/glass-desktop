#![forbid(unsafe_code)]
pub mod picks;
struct Parser<'a>(&'a str, bool);
impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        self.0 = self.0.trim_start();
        if let Some(rest) = self.0.strip_prefix(c) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
    fn expr(&mut self, min: u8) -> Option<f64> {
        self.1 = false;
        let mut value = if self.take('-') {
            -self.expr(3)?
        } else if self.take('+') {
            self.expr(3)?
        } else if self.take('(') {
            let inner = self.expr(0)?;
            if !self.take(')') {
                return None;
            }
            self.1 = false;
            inner
        } else {
            let n = self
                .0
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b'.')
                .count();
            let mut n = n;
            if self.0[n..].starts_with(['e', 'E']) {
                n += 1;
                if self.0[n..].starts_with(['+', '-']) {
                    n += 1
                }
                n += self.0[n..].bytes().take_while(u8::is_ascii_digit).count();
            }
            let (num, rest) = self.0.split_at(n);
            self.0 = rest;
            let num = num.parse::<f64>().ok()?;
            if !num.is_finite() {
                return None;
            }
            let tail = rest.trim_start();
            if let Some(after) = tail.strip_prefix('%')
                && !after
                    .trim_start()
                    .starts_with(|c: char| c.is_ascii_digit() || c == '(' || c == '.')
            {
                self.0 = after;
                self.1 = true;
                num / 100.
            } else {
                num
            }
        };

        loop {
            self.0 = self.0.trim_start();
            let op = self.0.chars().next().unwrap_or(' ');
            let prec = match op {
                '+' | '-' => 1,
                '*' | '/' | '%' => 2,
                '^' => 3,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.take(op);
            let right = self.expr(if op == '^' { prec } else { prec + 1 })?;
            let right = if self.1 && matches!(op, '+' | '-') {
                right * value
            } else {
                right
            };
            self.1 = false;
            value = match op {
                '%' => value % right,
                '+' => value + right,
                '-' => value - right,
                '*' => value * right,
                '/' => value / right,
                _ => value.powf(right),
            };
            if !value.is_finite() {
                return None;
            }
        }
        value.is_finite().then_some(value)
    }
}
pub fn calculate(query: &str) -> Option<f64> {
    if query.len() > 256 {
        return None;
    }
    let mut text = query
        .trim()
        .strip_prefix('=')
        .unwrap_or(query)
        .to_ascii_lowercase()
        .replace(['x', '\u{d7}'], "*")
        .replace('\u{f7}', "/");
    let expression = text.trim();
    let date = expression.matches('-').count() >= 2
        && expression
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if date
        || (!query.trim().starts_with('=') && !expression.contains(['+', '-', '*', '/', '%', '^']))
    {
        return None;
    }
    if let Some((a, b)) = text.split_once("of") {
        let left = a.trim().strip_suffix('%')?;
        if b.contains("of") {
            return None;
        }
        text = format!("({left})/100*({b})");
    }
    text = ungroup(&text)?;
    let mut p = Parser(&text, false);
    let value = p.expr(0)?;
    p.0.trim().is_empty().then_some(value)
}
/// Thousands commas removed; None if a comma is anywhere else ("1,2").
fn ungroup(text: &str) -> Option<String> {
    for part in text
        .split(|c: char| !c.is_ascii_digit() && c != ',')
        .filter(|p| p.contains(','))
    {
        let mut groups = part.split(',');
        if !(1..=3).contains(&groups.next()?.len()) || groups.any(|g| g.len() != 3) {
            return None;
        }
    }
    Some(text.replace(',', ""))
}
fn unit(name: &str) -> Option<(u8, f64, f64)> {
    let result = match name.trim().trim_start_matches('\u{b0}') {
        "c" | "celsius" => (9, 1., 0.),
        "f" | "fahrenheit" => (9, 5. / 9., -32.),
        "k" | "kelvin" => (9, 1., -273.15),
        "m" | "meter" | "meters" | "metre" | "metres" => (0, 1., 0.),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => (0, 1000., 0.),
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => (0, 0.01, 0.),
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => (0, 0.001, 0.),
        "mi" | "mile" | "miles" => (0, 1609.344, 0.),
        "ft" | "foot" | "feet" => (0, 0.3048, 0.),
        "in" | "inch" | "inches" => (0, 0.0254, 0.),
        "yd" | "yard" | "yards" => (0, 0.9144, 0.),
        "nmi" => (0, 1852., 0.),
        "kg" | "kgs" | "kilo" | "kilos" | "kilogram" | "kilograms" => (1, 1., 0.),
        "g" | "gram" | "grams" => (1, 0.001, 0.),
        "mg" | "milligram" | "milligrams" => (1, 0.000001, 0.),
        "lb" | "lbs" | "pound" | "pounds" => (1, 0.45359237, 0.),
        "oz" | "ounce" | "ounces" => (1, 0.028349523125, 0.),
        "st" | "stone" | "stones" => (1, 6.35029318, 0.),
        "t" | "tonne" | "tonnes" => (1, 1000., 0.),
        "l" | "liter" | "liters" | "litre" | "litres" => (2, 1., 0.),
        "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => (2, 0.001, 0.),
        "gal" | "gallon" | "gallons" => (2, 3.785411784, 0.),
        "cup" | "cups" => (2, 0.2365882365, 0.),
        "tbsp" | "tablespoon" | "tablespoons" => (2, 0.0147867648, 0.),
        "tsp" | "teaspoon" | "teaspoons" => (2, 0.00492892159, 0.),
        "pt" | "pint" | "pints" => (2, 0.473176473, 0.),
        "m/s" | "mps" => (3, 1., 0.),
        "km/h" | "kmh" | "kph" => (3, 0.2777777778, 0.),
        "mph" => (3, 0.44704, 0.),
        "kn" | "knot" | "knots" => (3, 0.5144444444, 0.),
        "bit" | "bits" => (4, 0.125, 0.),
        "b" | "byte" | "bytes" => (4, 1., 0.),
        "kb" | "kib" => (4, 1024., 0.),
        "mb" | "mib" => (4, 1048576., 0.),
        "gb" | "gib" => (4, 1073741824., 0.),
        "tb" | "tib" => (4, 1099511627776., 0.),
        "ms" | "millisecond" | "milliseconds" => (5, 0.001, 0.),
        "s" | "sec" | "secs" | "second" | "seconds" => (5, 1., 0.),
        "min" | "mins" | "minute" | "minutes" => (5, 60., 0.),
        "h" | "hr" | "hrs" | "hour" | "hours" => (5, 3600., 0.),
        "d" | "day" | "days" => (5, 86400., 0.),
        "wk" | "week" | "weeks" => (5, 604800., 0.),
        "mo" | "month" | "months" => (5, 2629800., 0.),
        "yr" | "yrs" | "year" | "years" => (5, 31557600., 0.),
        _ => return None,
    };
    Some(result)
}
pub fn convert(n: f64, from: &str, to: &str) -> Option<f64> {
    let (a, f, b) = unit(&from.to_ascii_lowercase())?;
    let (c, g, d) = unit(&to.to_ascii_lowercase())?;
    let value = (n + b) * f / g - d;
    (a == c && value.is_finite()).then_some(value)
}
/// Approximate V1 fallback snapshot. Always display its date alongside the answer.
pub const AS_OF: &str = "2026-06-01";
pub const OFFLINE: &str = "USD 1 EUR 0.86 GBP 0.75 JPY 150 CHF 0.80 CAD 1.38 AUD 1.52 NZD 1.68 CNY 7.12 HKD 7.78 SGD 1.30 INR 88 PKR 281 BDT 122 LKR 300 NPR 141 AED 3.6725 SAR 3.75 QAR 3.64  KWD 0.307 BHD 0.376 OMR 0.385 JOD 0.709 TRY 41 EGP 48 ZAR 17.5 NGN 1500 KES 129 MAD 9.2 BRL 5.4 MXN 18.5 ARS 1400 CLP 950 COP 4000 PEN 3.6 RUB 85 UAH 41 PLN 3.65 CZK 21 HUF 345  RON 4.35 SEK 9.5 NOK 10.1 DKK 6.4 ISK 125 KRW 1400 THB 32.5 MYR 4.2 IDR 16300 PHP 57 VND 26000 TWD 30.5 ILS 3.4 AFN 68 IQD 1310";
pub fn currency(amount: f64, from: &str, to: &str, table: &str) -> Option<f64> {
    let rate = |code: &str| -> Option<f64> {
        let mut words = table.split_whitespace();
        while let Some(name) = words.next() {
            let value = words.next()?;
            if name.eq_ignore_ascii_case(code) {
                return value
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite() && *n > 0.);
            }
        }
        None
    };
    let answer = amount / rate(from)? * rate(to)?;
    answer.is_finite().then_some(answer)
}
#[test]
fn answers() {
    assert_eq!(calculate("-2^2"), Some(-4.));
    assert_eq!(calculate("2^-2"), Some(0.25));
    assert_eq!(calculate("2+3*4"), Some(14.));
    assert_eq!(calculate("2^(1+2)"), Some(8.));
    for bad in ["(1", "1/0", "1 2", "NaN", "+"] {
        assert_eq!(calculate(bad), None)
    }
    assert_eq!(convert(32., "F", "C"), Some(0.));
    assert_eq!(convert(1., "kg", "m"), None);
    assert_eq!(currency(1., "USD", "pkr", OFFLINE), Some(281.));
    assert_eq!(currency(1., "USD", "EUR", "USD 0 EUR 1"), None);
}

pub fn format_number(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0. {
        return Some("0".to_owned());
    }
    if value.abs() >= 1e15 || value.abs() < 1e-9 {
        let s = format!("{value:.4e}");
        let (n, e) = s.split_once('e')?;
        return Some(format!(
            "{}e{:+}",
            n.trim_end_matches('0').trim_end_matches('.'),
            e.parse::<i32>().ok()?
        ));
    }
    let s = format!("{:.10}", value.abs());
    let (integer, fraction) = s.split_once('.')?;
    let mut out = if value < 0. {
        "-".to_owned()
    } else {
        String::new()
    };
    for (i, c) in integer.chars().enumerate() {
        if i != 0 && (integer.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    let decimal = fraction.trim_end_matches('0');
    if !decimal.is_empty() {
        out.push('.');
        out.push_str(decimal)
    }
    Some(out)
}
#[test]
fn v1_examples() {
    for (s, expected) in [
        ("20% of 150", "30"),
        ("100 + 10%", "110"),
        ("10 % 3", "1"),
        ("0.1+0.2", "0.3"),
        ("=1e5", "100,000"),
        ("=1,000 + 1", "1,001"),
        ("1e-10", "1e-10"),
        ("2^3^2", "512"),
    ] {
        assert_eq!(
            calculate(s).and_then(format_number).as_deref(),
            Some(expected),
            "{s}"
        );
    }
    assert_eq!(convert(1., "litres", "ml"), Some(1000.));
    assert_eq!(convert(1., "week", "day"), Some(7.));
    assert!((convert(1., "mph", "km/h").expect("speed") - 1.609344).abs() < 0.000001);
}

#[test]
fn query_intent() {
    for q in [
        "2024",
        "2024-05-12",
        "=2024-05-12",
        "1e400^0",
        "(1e308*3)^0",
    ] {
        assert_eq!(calculate(q), None, "{q}");
    }
    assert_eq!(calculate("=2024"), Some(2024.));
    assert_eq!(calculate("+12"), Some(12.));
    assert_eq!(calculate("2+1e5"), Some(100002.));
}

/// Currency table with a source date (UTC days since 1970).
pub struct Rates {
    day: i64,
    table: String,
    builtin: bool,
}
impl Default for Rates {
    fn default() -> Self {
        Self {
            day: 20605,
            table: OFFLINE.into(),
            builtin: true,
        }
    }
}
impl Rates {
    pub fn parse(text: &str, today: i64) -> Option<Self> {
        let (stamp, table) = text.split_once('\n')?;
        let day = stamp.trim().parse().ok()?;
        if !(20605..=today).contains(&day) || table.len() > 65536 {
            return None;
        }
        let mut codes = std::collections::BTreeSet::new();
        let mut words = table.split_whitespace();
        while let Some(code) = words.next() {
            let rate = words.next()?.parse::<f64>().ok()?;
            if code.len() != 3
                || !code.bytes().all(|c| c.is_ascii_uppercase())
                || !codes.insert(code)
                || !rate.is_finite()
                || rate <= 0.
            {
                return None;
            }
        }
        if codes.len() < 2 || !codes.contains("USD") {
            return None;
        }
        Some(Self {
            day,
            table: table.into(),
            builtin: false,
        })
    }
    /// Called only by the worker. The query and currencies never enter the request.
    pub fn load(
        dir: &std::path::Path,
        now: i64,
        online: bool,
        fetch: impl FnOnce() -> Option<String>,
    ) -> Self {
        use std::fs;
        let day = now.div_euclid(86400);
        let file = dir.join("rates.txt");
        let cached = fs::metadata(&file)
            .ok()
            .filter(|m| m.len() < 66000)
            .and_then(|_| fs::read_to_string(&file).ok())
            .and_then(|s| Self::parse(&s, day))
            .unwrap_or_default();
        if !online || cached.day >= day || fs::create_dir_all(dir).is_err() {
            return cached;
        }
        let attempt = dir.join("rates-attempt");
        if fs::read_to_string(&attempt)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|t| (0..86400).contains(&now.saturating_sub(t)))
            || fs::write(attempt, now.to_string()).is_err()
        {
            return cached;
        }
        if let Some(text) = fetch()
            && let Some(next) = Self::parse(&text, day)
            && next.day >= cached.day
        {
            let tmp = dir.join("rates.tmp");
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(tmp, file);
            }
            return next;
        }
        cached
    }
}
pub struct Answer {
    pub value: String,
    pub note: String,
    pub stale: bool,
}
fn money(q: &str, local: &str, table: &str) -> Option<(f64, String, String)> {
    if !q.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut text = q.to_owned();
    for (symbol, code) in [
        ("us$", "usd"),
        ("r$", "brl"),
        ("zł", "pln"),
        ("$", "usd"),
        ("€", "eur"),
        ("£", "gbp"),
        ("¥", "jpy"),
        ("₹", "inr"),
        ("₨", "pkr"),
        ("₩", "krw"),
        ("₺", "try"),
        ("₽", "rub"),
        ("฿", "thb"),
        ("₫", "vnd"),
        ("₦", "ngn"),
        ("₱", "php"),
        ("₪", "ils"),
    ] {
        if text.contains(symbol) {
            text = text.replace(symbol, &format!(" {code} "));
        }
    }
    let alias = |word: &str| match word {
        "dollar" => "usd",
        "dollars" => "usd",
        "buck" => "usd",
        "bucks" => "usd",
        "euro" => "eur",
        "euros" => "eur",
        "pound" => "gbp",
        "pounds" => "gbp",
        "sterling" => "gbp",
        "quid" => "gbp",
        "yen" => "jpy",
        "yuan" => "cny",
        "rmb" => "cny",
        "renminbi" => "cny",
        "rupee" => "pkr",
        "rupees" => "pkr",
        "rs" => "pkr",
        "pkr" => "pkr",
        "indian rupee" => "inr",
        "indian rupees" => "inr",
        "pakistani rupee" => "pkr",
        "pakistani rupees" => "pkr",
        "dirham" => "aed",
        "dirhams" => "aed",
        "riyal" => "sar",
        "riyals" => "sar",
        "saudi riyal" => "sar",
        "qatari riyal" => "qar",
        "franc" => "chf",
        "francs" => "chf",
        "lira" => "try",
        "ruble" => "rub",
        "rubles" => "rub",
        "rouble" => "rub",
        "roubles" => "rub",
        "peso" => "mxn",
        "pesos" => "mxn",
        "baht" => "thb",
        "ringgit" => "myr",
        "rand" => "zar",
        "naira" => "ngn",
        "shekel" => "ils",
        "shekels" => "ils",
        "canadian dollar" => "cad",
        "australian dollar" => "aud",
        "aussie" => "aud",
        "loonie" => "cad",
        "taka" => "bdt",
        "dinar" => "kwd",
        "kuwaiti dinar" => "kwd",
        _ => "",
    };
    let mut parts = text.split_whitespace().peekable();
    let mut codes = Vec::new();
    let mut amount: Option<f64> = None;
    let mut connector = false;
    while let Some(word) = parts.next() {
        if matches!(word, "to" | "in" | "as" | "into" | "=") {
            if connector || codes.len() != 1 || amount.is_none() {
                return None;
            }
            connector = true;
            continue;
        }
        if matches!(word, "thousand" | "million" | "billion") {
            amount = Some(
                amount?
                    * match word {
                        "thousand" => 1e3,
                        "million" => 1e6,
                        _ => 1e9,
                    },
            );
            continue;
        }
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            if amount.is_some() {
                return None;
            }
            let i = word
                .find(|c: char| c.is_ascii_alphabetic())
                .unwrap_or(word.len());
            let (v, unit) = word.split_at(i);
            if v.contains(',') {
                let (whole, frac) = v.split_once('.').unwrap_or((v, ""));
                let mut groups = whole.split(',');
                if frac.contains(',')
                    || !(1..=3).contains(&groups.next()?.len())
                    || groups.any(|g| g.len() != 3)
                {
                    return None;
                }
            }
            amount = Some(
                v.replace(',', "").parse::<f64>().ok()?
                    * match unit {
                        "" => 1.,
                        "k" => 1e3,
                        "m" | "mn" => 1e6,
                        "b" | "bn" => 1e9,
                        _ => return None,
                    },
            );
            continue;
        }
        if let Some(next) = parts.peek() {
            let code = alias(&format!("{word} {next}"));
            if !code.is_empty() {
                codes.push(code);
                parts.next();
                continue;
            }
        }
        let code = alias(word);
        codes.push(if !code.is_empty() {
            code
        } else if word.len() == 3 && word.bytes().all(|b| b.is_ascii_alphabetic()) {
            word
        } else {
            return None;
        });
    }
    let (from, to) = match *codes.as_slice() {
        [from, to] if from != to => (from, to),
        [from]
            if !connector
                && !matches!(
                    from,
                    "all"
                        | "try"
                        | "mad"
                        | "bam"
                        | "top"
                        | "cup"
                        | "sos"
                        | "pen"
                        | "php"
                        | "gel"
                        | "mop"
                        | "bob"
                        | "ron"
                        | "nad"
                        | "kid"
                        | "imp"
                        | "kgs"
                ) =>
        {
            (
                from,
                // A local currency missing from the table must not hide the answer.
                if !local.is_empty() && !from.eq_ignore_ascii_case(local) && listed(table, local) {
                    local
                } else if from == "usd" {
                    "eur"
                } else {
                    "usd"
                },
            )
        }
        _ => return None,
    };
    if !listed(table, from) || !listed(table, to) {
        return None;
    }
    Some((amount?, from.into(), to.into()))
}
fn listed(table: &str, code: &str) -> bool {
    table
        .split_whitespace()
        .step_by(2)
        .any(|v| v.eq_ignore_ascii_case(code))
}
#[test]
fn local_currency_missing_from_rates() {
    let pair = |q, local| money(q, local, OFFLINE).map(|(_, f, t)| (f, t));
    let s = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    assert_eq!(pair("100 usd", "xof"), s("usd", "eur"));
    assert_eq!(pair("100 gbp", "xof"), s("gbp", "usd"));
    assert_eq!(pair("100 gbp", "pkr"), s("gbp", "pkr"));
    assert_eq!(pair("100 pkr", "pkr"), s("pkr", "usd"));
    assert_eq!(pair("100 usd to xof", "xof"), None);
    assert_eq!(pair("100 gbp", ""), s("gbp", "usd"));
}
fn price(v: f64) -> String {
    if v == 0. || v.abs() >= 1. {
        let mut value = format!("{v:.2}");
        let mut i = value.len() - 3;
        while i > 3 + usize::from(v.is_sign_negative()) {
            i -= 3;
            value.insert(i, ',');
        }
        return value;
    }
    let digits = (3. - v.abs().log10().floor()) as usize;
    if digits > 12 {
        format!("{v:.3e}")
    } else {
        format!("{v:.digits$}")
    }
}
pub fn answer(
    query: &str,
    now: i64,
    rates: &Rates,
    offset: impl Fn(&str, i64) -> Option<i64>,
) -> Option<Answer> {
    answer_clock(query, now, rates, offset, true)
}
pub fn answer_clock(
    query: &str,
    now: i64,
    rates: &Rates,
    offset: impl Fn(&str, i64) -> Option<i64>,
    hour24: bool,
) -> Option<Answer> {
    regional_answer(query, now, rates, offset, hour24, "usd")
}
pub fn regional_answer(
    query: &str,
    now: i64,
    rates: &Rates,
    offset: impl Fn(&str, i64) -> Option<i64>,
    hour24: bool,
    local: &str,
) -> Option<Answer> {
    let q = query.trim().to_lowercase();
    let simple = |value: String, note: &str| {
        Some(Answer {
            value,
            note: note.into(),
            stale: false,
        })
    };
    let phrase = q.trim_end_matches('?').trim_end();
    let prefixes = [
        "what is the ",
        "what's the ",
        "what is ",
        "what's ",
        "what ",
    ];
    let phrase = prefixes
        .iter()
        .find_map(|p| phrase.strip_prefix(p))
        .unwrap_or(phrase);
    if let Some(city) = [
        "time is it in ",
        "time is it at ",
        "time in ",
        "time at ",
        "time ",
    ]
    .iter()
    .find_map(|p| phrase.strip_prefix(p))
    .or_else(|| phrase.strip_suffix(" time"))
    {
        let city = city.trim();
        let zone = match city {
            "tokyo" | "japan" | "osaka" => "Asia/Tokyo",
            "london" | "uk" | "dublin" | "lisbon" => "GMT Standard Time",
            "new york" | "nyc" | "toronto" | "miami" | "boston" | "washington" => {
                "Eastern Standard Time"
            }
            "los angeles" | "la" | "san francisco" | "seattle" | "vancouver" => {
                "Pacific Standard Time"
            }
            "chicago" | "dallas" | "houston" => "Central Standard Time",
            "denver" => "Mountain Standard Time",
            "dubai" | "abu dhabi" | "uae" => "Arabian Standard Time",
            "karachi" | "lahore" | "islamabad" | "pakistan" => "Pakistan Standard Time",
            "delhi" | "new delhi" | "mumbai" | "kolkata" | "india" | "bangalore" => {
                "India Standard Time"
            }
            "dhaka" => "Bangladesh Standard Time",
            "beijing" | "shanghai" | "hong kong" | "china" => "China Standard Time",
            "singapore" | "kuala lumpur" | "manila" => "Singapore Standard Time",
            "sydney" | "melbourne" | "canberra" => "AUS Eastern Standard Time",
            "auckland" | "wellington" => "New Zealand Standard Time",
            "paris" | "berlin" | "rome" | "madrid" | "amsterdam" | "vienna" | "zurich"
            | "stockholm" | "oslo" => "W. Europe Standard Time",
            "istanbul" | "ankara" => "Turkey Standard Time",
            "moscow" => "Russian Standard Time",
            "cairo" => "Egypt Standard Time",
            "riyadh" | "doha" | "kuwait" | "baghdad" | "mecca" => "Arab Standard Time",
            "tehran" => "Iran Standard Time",
            "kabul" => "Afghanistan Standard Time",
            "mexico city" => "Central Standard Time (Mexico)",
            "sao paulo" | "são paulo" | "rio" => "E. South America Standard Time",
            "johannesburg" | "cape town" => "South Africa Standard Time",
            "lagos" => "W. Central Africa Standard Time",
            "nairobi" | "addis ababa" => "E. Africa Standard Time",
            "seoul" => "Korea Standard Time",
            "bangkok" | "jakarta" | "hanoi" => "SE Asia Standard Time",
            "jerusalem" | "tel aviv" => "Israel Standard Time",
            "reykjavik" | "accra" => "Greenwich Standard Time",
            _ => return None,
        };
        let delta = offset(zone, now)?;
        let local = now.checked_add(delta)?;
        let day = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]
            [local.div_euclid(86400).rem_euclid(7) as usize];
        let t = local.rem_euclid(86400);
        let (h, m) = (t / 3600, t / 60 % 60);
        let value = if hour24 {
            format!("{h:02}:{m:02}")
        } else {
            format!(
                "{}:{m:02} {}",
                (h + 11) % 12 + 1,
                if h < 12 { "AM" } else { "PM" }
            )
        };
        let gap = match offset("", now) {
            None => String::new(),
            Some(here) if here == delta => " · same time".into(),
            Some(here) => {
                let diff = delta - here;
                format!(
                    " · {} h {}",
                    format_number(diff.abs() as f64 / 3600.)?,
                    if diff < 0 { "behind" } else { "ahead" }
                )
            }
        };
        let label = match city {
            "uk" | "uae" | "nyc" | "la" => city.to_uppercase(),
            _ => city
                .split_whitespace()
                .map(|w| {
                    let mut chars = w.chars();
                    format!(
                        "{}{}",
                        chars.next().unwrap_or_default().to_uppercase(),
                        chars.as_str()
                    )
                })
                .collect::<Vec<_>>()
                .join(" "),
        };
        return simple(value, &format!("{label} · {day}{gap}"));
    }
    if let Some(n) = calculate(&q) {
        return simple(format_number(n)?, "Calculator");
    }
    let mut words: Vec<&str> = q.split_whitespace().collect();
    // "10kg": a number with its unit attached. "1e3" stays a number ("e3" is no unit).
    if let Some(&first) = words.first()
        && let Some(at) = first.find(|c: char| !(c.is_ascii_digit() || ".,+-".contains(c)))
        && at > 0
        && unit(&first[at..]).is_some()
    {
        words.splice(..1, [&first[..at], &first[at..]]);
    }
    if let [raw, from, "to" | "in" | "as", to] = words[..]
        && let Some(n) = ungroup(raw).and_then(|n| n.parse().ok())
        && let Some(v) = convert(n, from, to)
    {
        return simple(format!("{} {to}", format_number(v)?), "Conversion");
    }
    let (n, from, to) = money(&q, local, &rates.table)?;
    let v = currency(n, &from, &to, &rates.table)?;
    let age = now.div_euclid(86400).saturating_sub(rates.day);
    let note = if rates.builtin {
        format!("Built-in rates · {AS_OF}")
    } else {
        format!(
            "ExchangeRate-API · {}",
            match age {
                0 => "today".into(),
                1 => "1 day old".into(),
                _ => format!("{age} days old"),
            }
        )
    };
    Some(Answer {
        value: format!("{} {}", price(v), to.to_ascii_uppercase()),
        note,
        stale: age > 7,
    })
}
#[test]
fn offline_answers() {
    let now = 20700 * 86400;
    let rates = Rates::parse("20692\nUSD 1 JPY 150", 20700).expect("fixture");
    let query = |q| {
        answer(q, now, &rates, |zone, _| {
            (zone == "Asia/Tokyo").then_some(32400)
        })
    };
    assert_eq!(query("time in Tokyo").expect("Tokyo").value, "09:00");
    assert!(
        !query("time in Tokyo")
            .expect("Tokyo")
            .note
            .contains("ahead")
    );
    assert!(query("2 usd to jpy").expect("stale").stale);
    assert_eq!(query("20% of 150").expect("percent").value, "30");
    for q in [
        "1 usd to eur",
        "1/0",
        "nan m to cm",
        "time in unknown",
        "2 usd to jpy extra",
    ] {
        assert!(query(q).is_none(), "{q}")
    }
    for bad in [
        "20701\nUSD 1 GBP 1",
        "20692\nUSD 1 XYZ NaN",
        "20692\nUSD 1 USD 2",
        "20692\nUSD 1 EUR 0",
    ] {
        assert!(Rates::parse(bad, 20700).is_none())
    }
    let dir = std::env::temp_dir().join(format!("glass-rates-{}", std::process::id()));
    let no = || panic!("unexpected fetch");
    assert!(Rates::load(&dir, now, false, no).builtin);
    let first = Rates::load(&dir, now, true, || Some("20693\nUSD 1 GBP 0.8".into()));
    assert!(!first.builtin);
    assert!(!Rates::load(&dir, now + 1, true, no).builtin);
    // A clock correction must not suppress refresh until the old clock catches up.
    std::fs::write(dir.join("rates-attempt"), (now + 86400).to_string()).expect("future timestamp");
    let corrected = Rates::load(&dir, now, true, || Some("20694\nUSD 1 GBP 0.9".into()));
    assert_eq!(corrected.day, 20694);
    assert_eq!(Rates::load(&dir, now + 1, true, no).day, 20694);
    for name in ["rates.txt", "rates-attempt"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir(dir);
}
#[test]
fn language_and_precision() {
    let rates = Rates::default();
    let query = |q: &str| {
        answer_clock(
            q,
            0,
            &rates,
            |z, _| Some(if z.is_empty() { 18000 } else { 19800 }),
            false,
        )
    };
    for text in [
        "$20",
        "50€ in $",
        "1k gbp pkr",
        "1,000 usd to pkr",
        "2.5 million rupees",
        "10 rs",
        "100 usd",
        "5 indian rupees to usd",
    ] {
        assert!(query(text).is_some(), "{text}")
    }
    for text in ["5 usd to usd", "1,2 usd", "1 usd to", "5 try"] {
        assert!(query(text).is_none(), "{text}")
    }
    assert_eq!(price(1. / 150.), "0.006667");
    assert_eq!(price(12.), "12.00");
    assert_eq!(price(280000000.), "280,000,000.00");
    assert_eq!(price(-123.), "-123.00");
    assert!(money("100 kgs", "usd", "KGS 88 USD 1").is_none());
    assert!(money("100 xyz", "usd", OFFLINE).is_none());
    assert_eq!(money("100 gbp", "cad", OFFLINE).expect("region").2, "cad");
    assert_eq!(money("100 cad", "cad", OFFLINE).expect("local").2, "usd");
    for q in [
        "mumbai time",
        "what time is it in Mumbai?",
        "time in Mumbai",
    ] {
        let a = query(q).expect("city");
        assert_eq!(a.value, "5:30 AM");
        assert!(a.note.contains("Mumbai · Thu · 0.5 h ahead"));
    }
}

/// The word or short phrase to define (V1 `ParseDefine`): "define serendipity", "meaning of life",
/// "what does ubiquitous mean?", "serendipity meaning". None for anything else.
pub fn define_word(q: &str) -> Option<String> {
    let s = q.trim().to_lowercase();
    let word = |w: &str| {
        let mut c = w.chars();
        c.next().is_some_and(|f| f.is_ascii_lowercase())
            && c.all(|c| c.is_ascii_lowercase() || c == '\'' || c == '-')
    };
    if let Some((w, tail)) = s.split_once(char::is_whitespace)
        && word(w)
        && matches!(tail.trim(), "meaning" | "definition")
    {
        return Some(w.into());
    }
    let rest = ["define", "definition of", "meaning of", "what does"]
        .iter()
        .find_map(|p| {
            s.strip_prefix(p)
                .filter(|r| r.starts_with(char::is_whitespace))
        })?;
    let rest = rest.trim().strip_suffix('?').unwrap_or(rest.trim());
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    if words.len() > 1 && words.last() == Some(&"mean") {
        words.pop();
    }
    (!words.is_empty() && words.len() <= 3 && words.iter().all(|w| word(w)))
        .then(|| words.join(" "))
}

/// The address to open for "github.com", "www.x.org/a" or "https://…" (V1 `AsUrl`); file names
/// like "readme.md" or "glass.exe" are not addresses.
pub fn as_url(q: &str) -> Option<String> {
    const TLDS: &str = " com net org io dev ai app co pk ae uk us me info edu gov tv gg xyz in de fr ca au jp eu ru ch nl se it es br ly so to fm cc site online store tech news blog page cloud ";
    let q = q.trim();
    if q.is_empty() || q.contains(char::is_whitespace) {
        return None;
    }
    let lower = q.to_lowercase();
    if ["http://", "https://"]
        .iter()
        .any(|p| lower.len() > p.len() && lower.starts_with(p))
    {
        return Some(q.into());
    }
    let host = lower.split('/').next()?;
    let (host, port) = host.split_once(':').unwrap_or((host, "1"));
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let tld = *labels.last()?;
    let ok = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_lowercase())
        && ((labels.len() >= 3 && labels[0] == "www") || TLDS.contains(&format!(" {tld} ")));
    ok.then(|| format!("https://{q}"))
}

/// Google's search address for `query` (V1 `WebHit`), escaped like `Uri.EscapeDataString`.
pub fn google(query: &str) -> String {
    use std::fmt::Write;
    let mut url = "https://www.google.com/search?q=".to_owned();
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            url.push(b as char)
        } else {
            let _ = write!(url, "%{b:02X}");
        }
    }
    url
}

#[test]
fn define_url_and_google() {
    // V1 PlusCheck, plus a few edges.
    assert_eq!(
        define_word("define serendipity").as_deref(),
        Some("serendipity")
    );
    assert_eq!(define_word("Meaning of life").as_deref(), Some("life"));
    assert_eq!(
        define_word("what does ubiquitous mean?").as_deref(),
        Some("ubiquitous")
    );
    assert_eq!(define_word("define ad hoc").as_deref(), Some("ad hoc"));
    assert_eq!(
        define_word("serendipity meaning").as_deref(),
        Some("serendipity")
    );
    assert_eq!(
        define_word("definition of well-being").as_deref(),
        Some("well-being")
    );
    for no in [
        "chrome",
        "define",
        "define 42",
        "defined word",
        "define a b c d",
        "what does",
    ] {
        assert_eq!(define_word(no), None, "{no}");
    }
    assert_eq!(as_url("github.com").as_deref(), Some("https://github.com"));
    assert_eq!(
        as_url("https://x.ai/a?b=1").as_deref(),
        Some("https://x.ai/a?b=1")
    );
    assert_eq!(
        as_url("www.example.zz").as_deref(),
        Some("https://www.example.zz")
    );
    assert_eq!(
        as_url("docs.python.org/3/").as_deref(),
        Some("https://docs.python.org/3/")
    );
    assert_eq!(
        as_url("localhost.dev:8080/x").as_deref(),
        Some("https://localhost.dev:8080/x")
    );
    for no in [
        "readme.md",
        "glass.exe",
        "5.5",
        "hello world.com",
        "www.zz",
        "a..com",
        "file:///c:/x",
        "https://",
        "x.com:",
    ] {
        assert_eq!(as_url(no), None, "{no}");
    }
    assert_eq!(
        google("c++ & café"),
        "https://www.google.com/search?q=c%2B%2B%20%26%20caf%C3%A9"
    );
    assert_eq!(
        google("a-b_c.d~"),
        "https://www.google.com/search?q=a-b_c.d~"
    );
}

#[test]
fn conversions_take_joined_units_and_thousands_commas() {
    let ask = |q| answer_clock(q, 0, &Rates::default(), |_, _| None, true).map(|a| a.value);
    assert_eq!(ask("10kg to lb").as_deref(), Some("22.0462262185 lb"));
    assert_eq!(
        ask("1,000 km to miles").as_deref(),
        Some("621.3711922373 miles")
    );
    assert_eq!(ask("1,000m to km").as_deref(), Some("1 km"));
    assert_eq!(ask("32\u{b0}f to c").as_deref(), Some("0 c"));
    assert_eq!(ask("1e3 m to km").as_deref(), Some("1 km"));
    assert_eq!(ask("1,2 km to m"), None);
}
