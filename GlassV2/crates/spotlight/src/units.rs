//! Units and money: "5 km to miles" as a conversion whose first number can be dragged.
//! Pure; the window draws the card.
use crate::{Rates, currency, format_number, money, price, ungroup};

const TEMPERATURE: u8 = 9;
/// (what it measures, its size in that kind's base unit, what to add before that, its names in
/// small letters).
type Unit = (u8, f64, f64, &'static [&'static str]);
#[rustfmt::skip]
static UNITS: &[Unit] = &[
    (TEMPERATURE, 1., 0., &["c", "celsius", "degrees c", "degrees celsius"]),
    (TEMPERATURE, 5. / 9., -32., &["f", "fahrenheit", "degrees f", "degrees fahrenheit"]),
    (TEMPERATURE, 1., -273.15, &["k", "kelvin"]),
    (0, 1., 0., &["m", "meter", "meters", "metre", "metres"]),
    (0, 1000., 0., &["km", "kilometer", "kilometers", "kilometre", "kilometres"]),
    (0, 0.01, 0., &["cm", "centimeter", "centimeters", "centimetre", "centimetres"]),
    (0, 0.001, 0., &["mm", "millimeter", "millimeters", "millimetre", "millimetres"]),
    (0, 1e-6, 0., &["\u{b5}m", "\u{3bc}m", "um", "micron", "microns", "micrometer", "micrometers", "micrometre", "micrometres"]),
    (0, 1e-9, 0., &["nm", "nanometer", "nanometers", "nanometre", "nanometres"]),
    (0, 9460730472580800., 0., &["ly", "light year", "light years", "light-year", "light-years", "lightyear", "lightyears"]),
    (0, 1609.344, 0., &["mi", "mile", "miles"]),
    (0, 0.3048, 0., &["ft", "foot", "feet"]),
    (0, 0.0254, 0., &["in", "inch", "inches"]),
    (0, 0.9144, 0., &["yd", "yard", "yards"]),
    (0, 1852., 0., &["nmi", "nautical mile", "nautical miles"]),
    (1, 1., 0., &["kg", "kgs", "kilo", "kilos", "kilogram", "kilograms"]),
    (1, 0.001, 0., &["g", "gram", "grams"]),
    (1, 0.000001, 0., &["mg", "milligram", "milligrams"]),
    (1, 0.45359237, 0., &["lb", "lbs", "pound", "pounds"]),
    (1, 0.028349523125, 0., &["oz", "ounce", "ounces"]),
    (1, 6.35029318, 0., &["st", "stone", "stones"]),
    (1, 1000., 0., &["t", "tonne", "tonnes"]),
    (2, 1., 0., &["l", "liter", "liters", "litre", "litres"]),
    (2, 0.001, 0., &["ml", "milliliter", "milliliters", "millilitre", "millilitres"]),
    (2, 3.785411784, 0., &["gal", "gallon", "gallons"]),
    (2, 4.54609, 0., &["uk gal", "uk gallon", "uk gallons", "imperial gallon", "imperial gallons"]),
    (2, 0.946352946, 0., &["qt", "quart", "quarts"]),
    (2, 0.2365882365, 0., &["cup", "cups"]),
    (2, 0.0295735295625, 0., &["fl oz", "floz", "fluid ounce", "fluid ounces"]),
    (2, 0.0147867648, 0., &["tbsp", "tablespoon", "tablespoons"]),
    (2, 0.00492892159, 0., &["tsp", "teaspoon", "teaspoons"]),
    (2, 0.473176473, 0., &["pt", "pint", "pints"]),
    (2, 0.56826125, 0., &["uk pt", "uk pint", "uk pints", "imperial pint", "imperial pints"]),
    (3, 1., 0., &["m/s", "mps", "meters per second", "metres per second"]),
    (3, 0.2777777778, 0., &["km/h", "kmh", "kph", "kilometers per hour", "kilometres per hour"]),
    (3, 0.44704, 0., &["mph", "mile per hour", "miles per hour"]),
    (3, 0.5144444444, 0., &["kn", "knot", "knots"]),
    (4, 0.125, 0., &["bit", "bits"]),
    (4, 1., 0., &["b", "byte", "bytes"]),
    (4, 1024., 0., &["kb", "kib"]),
    (4, 1048576., 0., &["mb", "mib"]),
    (4, 1073741824., 0., &["gb", "gib"]),
    (4, 1099511627776., 0., &["tb", "tib"]),
    (5, 0.001, 0., &["ms", "millisecond", "milliseconds"]),
    (5, 1., 0., &["s", "sec", "secs", "second", "seconds"]),
    (5, 60., 0., &["min", "mins", "minute", "minutes"]),
    (5, 3600., 0., &["h", "hr", "hrs", "hour", "hours"]),
    (5, 86400., 0., &["d", "day", "days"]),
    (5, 604800., 0., &["wk", "week", "weeks"]),
    (5, 2629800., 0., &["mo", "month", "months"]),
    (5, 31557600., 0., &["yr", "yrs", "year", "years"]),
    (6, 1., 0., &["m\u{b2}", "m2", "sqm", "sq m", "square meter", "square meters", "square metre", "square metres"]),
    (6, 1e6, 0., &["km\u{b2}", "km2", "sq km", "square kilometer", "square kilometers", "square kilometre", "square kilometres"]),
    (6, 0.0001, 0., &["cm\u{b2}", "cm2", "sq cm", "square centimeter", "square centimeters", "square centimetre", "square centimetres"]),
    (6, 0.09290304, 0., &["ft\u{b2}", "ft2", "sqft", "sq ft", "square foot", "square feet"]),
    (6, 4046.8564224, 0., &["acre", "acres"]),
    (6, 10000., 0., &["ha", "hectare", "hectares"]),
    (7, 100000., 0., &["bar", "bars"]),
    (7, 6894.757293168, 0., &["psi"]),
    (7, 101325., 0., &["atm", "atmosphere", "atmospheres"]),
    (7, 1000., 0., &["kpa", "kilopascal", "kilopascals"]),
    (7, 133.322387415, 0., &["mmhg"]),
    (8, 1., 0., &["j", "joule", "joules"]),
    (8, 1000., 0., &["kj", "kilojoule", "kilojoules"]),
    (8, 4184., 0., &["kcal", "kcals", "kilocalorie", "kilocalories"]),
    (8, 3600., 0., &["wh", "watt hour", "watt hours"]),
    (8, 3600000., 0., &["kwh", "kilowatt hour", "kilowatt hours"]),
    (10, 1., 0., &["w", "watt", "watts"]),
    (10, 1000., 0., &["kw", "kilowatt", "kilowatts"]),
    (10, 745.69987158227, 0., &["hp", "horsepower"]),
    (10, 735.49875, 0., &["ps"]),
    (11, std::f64::consts::PI / 180., 0., &["\u{b0}", "deg", "degree", "degrees"]),
    (11, 1., 0., &["rad", "radian", "radians"]),
];
fn unit(name: &str) -> Option<&'static Unit> {
    let find = |name: &str| UNITS.iter().find(|u| u.3.contains(&name));
    find(name).or_else(|| find(name.trim_start_matches('\u{b0}')))
}
/// Fuel use: whether it counts fuel on a way (else the way on some fuel), and its size in
/// litres on 100 km or km on a litre.
fn fuel(name: &str) -> Option<(bool, f64)> {
    Some(match name {
        "l/100km" | "l/100 km" | "liters per 100 km" | "litres per 100 km" => (true, 1.),
        "mpg" | "miles per gallon" => (false, 1.609344 / 3.785411784),
        "uk mpg" | "mpg uk" | "imperial mpg" => (false, 1.609344 / 4.54609),
        "km/l" | "kmpl" => (false, 1.),
        _ => return None,
    })
}
/// How a unit is written: as typed, but signs as they should be. What it gives can be typed again.
fn sign(name: &str) -> &str {
    let bare = name.trim_start_matches('\u{b0}');
    match bare {
        "c" | "celsius" | "degrees c" | "degrees celsius" => "\u{b0}C",
        "f" | "fahrenheit" | "degrees f" | "degrees fahrenheit" => "\u{b0}F",
        "k" | "kelvin" => "K",
        "um" | "\u{3bc}m" => "\u{b5}m",
        "l" => "L",
        "ml" => "mL",
        "b" => "B",
        "kb" => "KB",
        "mb" => "MB",
        "gb" => "GB",
        "tb" => "TB",
        "m2" | "sqm" | "sq m" => "m\u{b2}",
        "km2" | "sq km" => "km\u{b2}",
        "cm2" | "sq cm" => "cm\u{b2}",
        "ft2" | "sqft" | "sq ft" => "ft\u{b2}",
        "kpa" => "kPa",
        "mmhg" => "mmHg",
        "j" => "J",
        "kj" => "kJ",
        "wh" => "Wh",
        "kwh" => "kWh",
        "w" => "W",
        "kw" => "kW",
        "ps" => "PS",
        "l/100km" | "l/100 km" => "L/100 km",
        "km/l" => "km/L",
        "uk mpg" | "mpg uk" => "UK mpg",
        "" => name,
        _ => bare,
    }
}
#[derive(Clone, Copy)]
enum Law {
    /// The size and the addend of the first unit, and of the second.
    Units([f64; 2], [f64; 2]),
    /// More of one is less of the other: this divided by the number.
    Fuel(f64),
}
/// Between two units; the names in small letters.
fn law(from: &str, to: &str) -> Option<Law> {
    if let (Some(a), Some(b)) = (unit(from), unit(to)) {
        return (a.0 == b.0).then_some(Law::Units([a.1, a.2], [b.1, b.2]));
    }
    let ((a, f), (b, g)) = (fuel(from)?, fuel(to)?);
    Some(if a == b {
        Law::Units([f, 0.], [g, 0.])
    } else {
        Law::Fuel(100. / f / g)
    })
}
/// The unit whose name is still being typed: "mil" on its way to "mile".
fn finished(from: &str, to: &str) -> Option<&'static str> {
    if to.len() < 2 {
        return None;
    }
    (UNITS.iter().flat_map(|u| u.3).copied())
        .filter(|name| name.starts_with(to) && law(from, name).is_some())
        .min_by_key(|name| name.len())
}
impl Law {
    fn value(self, x: f64) -> f64 {
        match self {
            Law::Units([f, b], [g, d]) => (x + b) * f / g - d,
            Law::Fuel(k) => k / x,
        }
    }
}
pub fn convert(n: f64, from: &str, to: &str) -> Option<f64> {
    let value = law(&from.to_lowercase(), &to.to_lowercase())?.value(n);
    value.is_finite().then_some(value)
}

/// "5 km to miles": the number typed, the two units, and the slider's way for the number.
#[derive(Clone)]
pub struct Conversion {
    pub from: f64,
    a: String,
    b: String,
    law: Law,
    money: bool,
    /// After a swap: the exact first number it gave, shown rounded, and the one before it.
    swapped: Option<[f64; 2]>,
    /// The slider's two ends. They stay while a drag is on, whatever [`Conversion::at`] says.
    pub range: [f64; 2],
}
/// The conversion in `query`, units or money (`local` is the PC's own currency).
pub fn conversion(query: &str, local: &str, rates: &Rates) -> Option<Conversion> {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let units = |words: &[&str], finish: bool| {
        let from = ungroup(words.first()?)?.parse().ok()?;
        // The first connector with a unit on both sides: "in" is an inch too.
        (2..words.len())
            .filter(|&i| matches!(words[i], "to" | "in" | "as"))
            .find_map(|i| {
                let (a, mut b) = (words[1..i].join(" "), words[i + 1..].join(" "));
                if finish {
                    b = finished(&a, &b)?.into();
                }
                Conversion::new(from, law(&a, &b)?, a, b, false)
            })
    };
    // "10kg": a number with its unit attached.
    let joined = words.first().and_then(|first| {
        let at = first.find(|c: char| !(c.is_ascii_digit() || ".,+-".contains(c)))?;
        let mut split = vec![&first[..at], &first[at..]];
        split.extend(&words[1..]);
        Some(split)
    });
    let either = |finish| units(&words, finish).or_else(|| units(joined.as_ref()?, finish));
    either(false)
        .or_else(|| {
            let (from, a, b) = money(&q, local, &rates.table)?;
            let law = Law::Units([currency(1., &a, &b, &rates.table)?, 0.], [1., 0.]);
            Conversion::new(from, law, a, b, true)
        })
        // Last, so half a name never takes the place of a whole one.
        .or_else(|| either(true))
}
impl Conversion {
    fn new(from: f64, law: Law, a: String, b: String, money: bool) -> Option<Self> {
        let mut c = Self {
            from,
            a,
            b,
            law,
            money,
            swapped: None,
            range: [0.; 2],
        };
        if !from.is_finite() || !c.value(from).is_finite() {
            return None;
        }
        c.range = c.room();
        Some(c)
    }
    /// The slider's ends for the number as it stands: 5 gets 0 to 10, 60 gets 0 to 100.
    fn room(&self) -> [f64; 2] {
        let x = self.from;
        let warm = unit(&self.a).is_some_and(|u| u.0 == TEMPERATURE);
        let (low, high) = match self.unit_a().as_str() {
            "\u{b0}C" if warm => (-40., 60.),
            "\u{b0}F" if warm => (-40., 140.),
            "K" if warm => (230., 330.),
            _ if x == 0. => (0., 10.),
            _ => (0., round(x.abs(), true)),
        };
        let high = if x < high { high } else { round(x, true) };
        let low = match self.law {
            Law::Fuel(_) => round(high / 100., false).min(x),
            _ if x >= low => low,
            _ if x >= 0. => 0.,
            _ => -round(-x, true),
        };
        [low, high]
    }
    /// What the first number `x` is in the second unit.
    pub fn value(&self, x: f64) -> f64 {
        self.law.value(x)
    }
    /// The number before the swap, while `x` is still what the swap gave.
    fn before(&self, x: f64) -> Option<f64> {
        self.swapped.filter(|s| s[0] == x).map(|s| s[1])
    }
    /// `x` as shown for the first number: as typed or dragged, and rounded where a swap made it.
    fn plain(&self, x: f64) -> f64 {
        match self.before(x) {
            Some(_) => near(x),
            None => clean(x),
        }
    }
    /// The first number as shown.
    pub fn left(&self, x: f64) -> String {
        format_number(self.plain(x)).unwrap_or_default()
    }
    /// The second number as shown and copied, for the first number `x`: "3.11".
    pub fn right(&self, x: f64) -> String {
        let v = self.value(x);
        if self.money {
            return price(v);
        }
        format_number(near(v)).unwrap_or_else(|| "\u{221e}".into())
    }
    fn name(&self, name: &str) -> String {
        if self.money {
            name.to_uppercase()
        } else {
            sign(name).to_owned()
        }
    }
    /// The first unit as written: "km", "°C", "USD".
    pub fn unit_a(&self) -> String {
        self.name(&self.a)
    }
    pub fn unit_b(&self) -> String {
        self.name(&self.b)
    }
    /// The two units whatever they were called: "mi" for "mile" and "miles". Both are the same
    /// for "5 m to meters".
    pub fn ids(&self) -> [&str; 2] {
        [&self.a, &self.b].map(|name| unit(name).map_or(name.as_str(), |u| u.3[0]))
    }
    /// "5 km = 3.11 miles".
    pub fn title(&self) -> String {
        let (x, a, b) = (self.from, self.unit_a(), self.unit_b());
        format!("{} {a} = {} {b}", self.left(x), self.right(x))
    }
    /// The search text that asks for this: "8 km to miles".
    pub fn query(&self) -> String {
        format!(
            "{} {} to {}",
            self.plain(self.from),
            self.unit_a(),
            self.unit_b()
        )
    }
    /// The whole answer in one line, as exact as it goes.
    pub(crate) fn exact(&self) -> Option<String> {
        let v = self.value(self.from);
        Some(if self.money {
            format!("{} {}", price(v), self.unit_b())
        } else {
            format!("{} {}", format_number(v)?, self.b)
        })
    }
    pub(crate) fn is_money(&self) -> bool {
        self.money
    }
    /// One step of the slider or an arrow key: about 1/100 of its way.
    pub fn step(&self) -> f64 {
        round((self.range[1] - self.range[0]) / 100., false)
    }
    /// Where the number stands on the slider, 0 to 1.
    pub fn part(&self) -> f32 {
        let [low, high] = self.range;
        ((self.from - low) / (high - low)).clamp(0., 1.) as f32
    }
    /// The number at this part of the slider, on a step.
    pub fn at(&self, part: f32) -> f64 {
        let [low, high] = self.range;
        let (x, step) = (
            low + f64::from(part.clamp(0., 1.)) * (high - low),
            self.step(),
        );
        clean((x / step).round() * step).clamp(low, high)
    }
    /// The number so many steps on (an arrow key). It may pass the slider's end, never zero.
    pub fn nudged(&self, steps: i32) -> f64 {
        let step = self.step();
        let x = clean(((self.from / step).round() + f64::from(steps)) * step);
        match self.law {
            Law::Fuel(_) => x.max(step),
            _ if self.range[0] < 0. => x,
            _ => x.max(0.),
        }
    }
    /// With the number `x` let go: the slider keeps its ends while the number is well inside.
    pub fn with(&self, x: f64) -> Self {
        let mut c = self.clone();
        c.from = x;
        if x < c.range[0] || x >= c.range[1] {
            c.range = c.room();
        }
        c
    }
    /// The other way round: "3.11 miles = 5 km". None where the answer is no number to start from.
    pub fn swapped(&self) -> Option<Self> {
        let law = match self.law {
            Law::Units(a, b) => Law::Units(b, a),
            fuel => fuel,
        };
        // Swapped back, the typed number returns as it was.
        let before = self.before(self.from);
        let from = before.unwrap_or_else(|| clean(self.value(self.from)));
        let mut to = Self::new(from, law, self.b.clone(), self.a.clone(), self.money)?;
        to.swapped = before.is_none().then_some([from, self.from]);
        Some(to)
    }
    /// The widest texts of the two numbers on the slider's whole way, for places of one width.
    pub fn widest(&self) -> [String; 2] {
        let ([low, high], step) = (self.range, self.step());
        let count = ((high - low) / step).round() as i32;
        let stops = || (0..=count).map(|i| clean(low + f64::from(i) * step));
        // A digit is about two commas wide.
        let wide = |s: &String| -> usize {
            (s.chars().map(|c| if c.is_ascii_digit() { 2 } else { 1 })).sum()
        };
        let all = || stops().chain([self.from]);
        [
            all().map(|x| self.left(x)).max_by_key(wide),
            all().map(|x| self.right(x)).max_by_key(wide),
        ]
        .map(Option::unwrap_or_default)
    }
}
/// `v` without the dust of the sums (0.30000000000000004): ten digits.
fn clean(v: f64) -> f64 {
    format!("{v:.9e}").parse().unwrap_or(v)
}
/// `v` as an answer shows it: two decimals, or three digits of a small number.
fn near(v: f64) -> f64 {
    let decimals = match v.abs() {
        n if n >= 1. || n == 0. => 2,
        n => (2. - n.log10().floor()).min(300.) as usize,
    };
    if v.abs() < 1e15 {
        format!("{v:.decimals$}").parse().unwrap_or(v)
    } else {
        v
    }
}
/// The next round number (1, 2 or 5 and noughts) above `x`, or the last one not above it.
fn round(x: f64, up: bool) -> f64 {
    let e = x.log10().floor() as i32;
    let mut all = (e - 1..=e + 1)
        .flat_map(|e| [1, 2, 5].map(|m| format!("{m}e{e}").parse::<f64>().unwrap_or(x)));
    if up {
        all.find(|n| *n > x).filter(|n| n.is_finite())
    } else {
        all.take_while(|n| *n <= x * (1. + 1e-9)).last()
    }
    .unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(q: &str) -> Conversion {
        conversion(q, "usd", &Rates::default()).unwrap_or_else(|| panic!("{q}"))
    }
    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1e-300)
    }
    #[test]
    fn every_unit_goes_there_and_back() {
        for (i, a) in UNITS.iter().enumerate() {
            for name in a.3 {
                assert!(std::ptr::eq(unit(name).expect(name), a), "{name} twice");
                assert!(
                    std::ptr::eq(unit(&sign(name).to_lowercase()).expect(name), a),
                    "{name} as written"
                );
            }
            for b in UNITS.iter().filter(|b| b.0 == a.0) {
                let there = convert(7.25, a.3[0], b.3[0]).expect("same kind");
                let back = convert(there, b.3[0], a.3[0]).expect("same kind");
                // (a temperature's addend eats digits of a small number)
                assert!((back - 7.25).abs() < 1e-9 * 7.25, "{i} {back}");
            }
        }
    }
    #[test]
    fn known_pairs() {
        for (n, a, b, value) in [
            (1., "acre", "m2", 4046.8564224),
            (1., "bar", "psi", 14.503773773),
            (100., "c", "f", 212.),
            (5., "l/100km", "mpg", 47.0429166667),
            (47.0429166667, "mpg", "l/100 km", 5.),
            (10., "km/l", "l/100km", 10.),
            (30., "mpg", "uk mpg", 36.0284977651),
            (1000., "mmhg", "kpa", 133.322387415),
            (1., "kwh", "kcal", 860.4206500956),
            (180., "deg", "rad", std::f64::consts::PI),
            (1., "uk pint", "ml", 568.26125),
            (1., "quart", "fl oz", 32.),
            (1000., "nm", "um", 1.),
            (1., "ly", "km", 9460730472580.8),
        ] {
            let got = convert(n, a, b).expect(a);
            assert!(near(got, value), "{n} {a} to {b}: {got}");
        }
        assert_eq!(convert(5., "mpg", "km"), None);
        assert_eq!(convert(0., "mpg", "l/100km"), None);
    }
    #[test]
    fn typed_ways() {
        for (q, title) in [
            ("5 km to miles", "5 km = 3.11 miles"),
            ("5 in in cm", "5 in = 12.7 cm"),
            ("5 in to cm", "5 in = 12.7 cm"),
            ("1 ft in in", "1 ft = 12 in"),
            (
                "100 Square Feet to m\u{b2}",
                "100 square feet = 9.29 m\u{b2}",
            ),
            ("16 fluid ounces in ml", "16 fluid ounces = 473.18 mL"),
            ("16fl oz in ml", "16 fl oz = 473.18 mL"),
            (
                "60 miles per hour to km/h",
                "60 miles per hour = 96.56 km/h",
            ),
            ("5 L/100 km to mpg", "5 L/100 km = 47.04 mpg"),
            ("5l/100km to mpg", "5 L/100 km = 47.04 mpg"),
            ("90\u{b0} to rad", "90 \u{b0} = 1.57 rad"),
            ("-10\u{b0}c to f", "-10 \u{b0}C = 14 \u{b0}F"),
            ("1,000 mm to m", "1,000 mm = 1 m"),
            ("3 mm to km", "3 mm = 0.000003 km"),
            ("100 usd to pkr", "100 USD = 28,100.00 PKR"),
            ("$20", "20 USD = 17.20 EUR"),
            // A name still being typed.
            ("5 km to mil", "5 km = 3.11 mile"),
            ("10km to mil", "10 km = 6.21 mile"),
            ("60 min to ho", "60 min = 1 hour"),
        ] {
            assert_eq!(ask(q).title(), title, "{q}");
        }
        for q in [
            "5 km",
            "5 km to",
            "5 km to kg",
            "5 km to xy",
            "5 kg to p",
            "100 usd to pk",
            "km to miles",
            "nan km to m",
            "in in in",
            "",
        ] {
            assert!(conversion(q, "usd", &Rates::default()).is_none(), "{q}");
        }
    }
    #[test]
    fn the_slider_fits_the_number() {
        for (q, range, step) in [
            ("0 kg to lb", [0., 10.], 0.1),
            ("0.003 kg to lb", [0., 0.005], 0.00005),
            ("5 kg to lb", [0., 10.], 0.1),
            ("60 kg to lb", [0., 100.], 1.),
            ("1e9 kg to lb", [0., 2e9], 2e7),
            ("-5 m to ft", [-10., 10.], 0.2),
            ("-10 c to f", [-40., 60.], 1.),
            ("300 c to f", [-40., 500.], 5.),
            ("-60 c to f", [-100., 60.], 1.),
            ("50 f to c", [-40., 140.], 1.),
            ("300 k to c", [230., 330.], 1.),
            ("5 l/100km to mpg", [0.1, 10.], 0.05),
        ] {
            let c = ask(q);
            assert_eq!((c.range, c.step()), (range, step), "{q}");
        }
    }
    #[test]
    fn a_drag_shows_what_letting_go_gives() {
        for q in [
            "5 km to miles",
            "0.003 g to oz",
            "20 c to f",
            "5 l/100km to mpg",
            "250 usd to jpy",
            "-3 m to ft",
        ] {
            let c = ask(q);
            let widest = c.widest().map(|w| w.len());
            for i in 0..=50u8 {
                let x = c.at(f32::from(i) / 50.);
                assert!((c.range[0]..=c.range[1]).contains(&x), "{q} {x}");
                assert!(c.right(x).len() <= widest[1] + 1, "{q} {x}");
                let let_go = c.with(x);
                assert_eq!(let_go.right(let_go.from), c.right(x), "{q} {x}");
                // The search text says the same number again.
                assert_eq!(ask(&let_go.query()).title(), let_go.title(), "{q} {x}");
            }
        }
        let c = ask("5 km to miles");
        assert_eq!(c.part(), 0.5);
        assert_eq!(c.at(0.8), 8.);
        assert_eq!(c.with(8.).query(), "8 km to miles");
        // Inside, the ends stay; at the end they grow.
        assert_eq!(c.with(0.4).range, [0., 10.]);
        assert_eq!(c.with(10.).range, [0., 20.]);
    }
    #[test]
    fn arrow_keys_step() {
        let c = ask("5 km to miles");
        assert_eq!((c.nudged(1), c.nudged(-1)), (5.1, 4.9));
        assert_eq!(ask("0 km to miles").nudged(-1), 0.);
        assert_eq!(ask("0 c to f").nudged(-1), -1.);
        assert!(ask("0.05 l/100km to mpg").nudged(-900) > 0.);
    }
    #[test]
    fn swap_and_swap_back() {
        for q in [
            "5 km to miles",
            "100 c to f",
            "5 l/100km to mpg",
            "100 usd to pkr",
        ] {
            let c = ask(q);
            let other = c.swapped().expect("a number");
            assert_eq!(other.swapped().expect("a number").title(), c.title(), "{q}");
        }
        let c = ask("5 km to miles").swapped().expect("a number");
        assert_eq!((c.unit_a(), c.right(c.from)), ("miles".into(), "5".into()));
    }
    #[test]
    fn a_swap_rounds_what_it_shows_and_keeps_the_exact_number() {
        let first = ask("3.3 km to miles");
        let c = first.swapped().expect("a number");
        assert_eq!(c.left(c.from), "2.05");
        assert_eq!(c.query(), "2.05 miles to km");
        assert_eq!(c.right(c.from), "3.3");
        assert_eq!(c.swapped().expect("a number").title(), first.title());
        // More digits than an answer shows come back too.
        let first = ask("5.1234 km to miles");
        let back = first.swapped().and_then(|c| c.swapped()).expect("a number");
        assert_eq!(back.query(), first.query());
        // Dragged since (the card sets the number itself): the swap starts from there.
        let mut c = c;
        c.from = 4.;
        let c = c.with(c.from).swapped().expect("a number");
        assert_eq!(c.title(), "6.44 km = 4 miles");
    }
    #[test]
    fn a_unit_has_one_id_whatever_it_is_called() {
        for q in ["5 km to mi", "5 km to mil", "5 km to mile", "5 km to miles"] {
            assert_eq!(ask(q).ids(), ["km", "mi"], "{q}");
        }
        assert_eq!(ask("5 miles to km").ids(), ["mi", "km"]);
        assert_eq!(ask("5 m to meters").ids(), ["m", "m"]);
        assert_eq!(ask("100 usd to pkr").ids(), ["usd", "pkr"]);
    }
}
