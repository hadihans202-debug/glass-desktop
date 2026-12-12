// Spotlight's instant answers: maths (+ - * / % ^ brackets, "20% of 150", "100 + 10%"), units, the time in another city, and
// currency (works offline: built-in rates, newer ones cached from the ECB and open.er-api.com at most once a day).
// Everything here is cheap and synchronous except Money.RefreshIfDue (a background thread). Queries are never logged.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;

namespace Glass
{
    public class Answer
    {
        public string Big;      // the result, large: "100", "3.1069 mi", "28,100.45 PKR"
        public string Sub;      // what was asked, small: "25 × 4", "100 USD · 1 USD = 281 PKR"
        public string Note;     // a small grey line under it (currency: where the rates are from)
        public bool Warn;       // the note is amber (old rates)
        public string Kind;     // math, unit, time, money
    }

    public static class Answers
    {
        public static Answer Try(string q, IFormatProvider f = null)
        {
            if (q == null) return null;
            q = q.Trim();
            if (q.Length == 0 || q.Length > 80) return null;
            if (f == null) f = CultureInfo.CurrentCulture;
            return Maths(q, f) ?? Units(q, f) ?? CityTime(q) ?? Currency(q, f);
        }

        // Plain numbers: no thousands separators beyond what the culture does; up to 10 decimals, trimmed
        public static string Num(double d, int decimals, IFormatProvider f)
        {
            if (Math.Abs(d) >= 1e15 || (d != 0 && Math.Abs(d) < 1e-9)) return d.ToString("0.####e+0", f);
            return Math.Round(d, decimals).ToString("#,0." + new string('#', decimals), f);
        }

        // ---------------------------------------------------------------- maths

        static readonly Regex MathChars = new Regex(@"^[\d\s.+\-*/^%()]+$"), HasOp = new Regex(@"\d\s*[+\-*/^%]\s*[\d(.]"), PercentOf = new Regex(@"^(.+?)\s*%\s*of\s*(.+)$");

        public static Answer Maths(string q, IFormatProvider f)
        {
            string e = q.Replace("×", "*").Replace("÷", "/").ToLowerInvariant();
            bool forced = e.StartsWith("=");
            if (forced) e = e.Substring(1).Trim();
            e = Regex.Replace(e, @"(?<=[\d)\s])x(?=[\d(\s])", "*");
            e = Regex.Replace(e, @"(?<=\d),(?=\d{3}\b)", "");
            Match of = PercentOf.Match(e);
            double? v;
            if (of.Success)
            {
                double? a = Eval(of.Groups[1].Value), b = Eval(of.Groups[2].Value);
                v = a.HasValue && b.HasValue ? a / 100 * b : null;
            }
            else
            {
                if (!MathChars.IsMatch(e) || (!forced && !HasOp.IsMatch(e))) return null;
                if (Regex.IsMatch(e, @"^\d+(-\d+){2,}$")) return null; // a date (2024-05-12), not a sum
                v = Eval(e);
            }
            if (!v.HasValue || double.IsNaN(v.Value) || double.IsInfinity(v.Value)) return null;
            return new Answer { Kind = "math", Big = Num(v.Value, 10, f), Sub = q.StartsWith("=") ? q.Substring(1).Trim() : q };
        }

        static double? Eval(string e)
        {
            try { var p = new Parser(e); double v = p.Expr(); return p.End() ? v : (double?)null; }
            catch (FormatException) { return null; }
        }

        // expr := term (+|- term)*; term := unary (*|/|% unary)*; unary := -unary | atom [^ unary]; atom := number [%] | ( expr )
        // A bare percent after + or - is of the left side ("100 + 10%" = 110); a % followed by a number is the remainder
        class Parser
        {
            readonly string s; int i;
            public Parser(string s) { this.s = s; }
            void Ws() { while (i < s.Length && s[i] == ' ') i++; }
            public bool End() { Ws(); return i >= s.Length; }
            char Peek() { Ws(); return i < s.Length ? s[i] : '\0'; }
            bool Eat(char c) { if (Peek() != c) return false; i++; return true; }
            bool OperandAfter(int pos) { while (pos < s.Length && s[pos] == ' ') pos++; return pos < s.Length && (char.IsDigit(s[pos]) || s[pos] == '(' || s[pos] == '.'); }

            public double Expr()
            {
                bool bare;
                double l = Term(out bare);
                while (true)
                {
                    char c = Peek();
                    if (c != '+' && c != '-') return l;
                    i++;
                    double r = Term(out bare);
                    if (bare) r = l * r;
                    l = c == '+' ? l + r : l - r;
                }
            }

            double Term(out bool bare)
            {
                bool b;
                double l = Unary(out b);
                int n = 1;
                while (true)
                {
                    char c = Peek();
                    if (c != '*' && c != '/' && c != '%') break;
                    i++; n++;
                    double r = Unary(out b);
                    if (c == '*') l *= r;
                    else { if (r == 0) throw new FormatException(); l = c == '/' ? l / r : l % r; }
                }
                bare = b && n == 1;
                return l;
            }

            double Unary(out bool bare)
            {
                if (Eat('-')) { double v = Unary(out bare); bare = false; return -v; }
                if (Eat('+')) return Unary(out bare);
                double b = Atom(out bare);
                if (Eat('^')) { bool x; double p = Unary(out x); bare = false; return Math.Pow(b, p); }
                return b;
            }

            double Atom(out bool bare)
            {
                bare = false;
                if (Eat('(')) { double v = Expr(); if (!Eat(')')) throw new FormatException(); return v; }
                Ws();
                int start = i;
                while (i < s.Length && (char.IsDigit(s[i]) || s[i] == '.')) i++;
                double d;
                if (i == start || !double.TryParse(s.Substring(start, i - start), NumberStyles.Float, CultureInfo.InvariantCulture, out d)) throw new FormatException();
                if (Peek() == '%' && !OperandAfter(i + 1)) { i++; bare = true; return d / 100; }
                return d;
            }
        }

        // ---------------------------------------------------------------- units

        class Unit { public string Kind, Symbol; public double Factor; }
        static readonly Dictionary<string, Unit> Table = MakeUnits();

        static Dictionary<string, Unit> MakeUnits()
        {
            var t = new Dictionary<string, Unit>(StringComparer.OrdinalIgnoreCase);
            // kind factor-to-base symbol names...   (bases: m, kg, l, m/s, byte, s; data in 1024s like Windows)
            string[] lines =
            {
                "len 1 m m meter meters metre metres", "len 1000 km km kilometer kilometers kilometre kilometres", "len 0.01 cm cm centimeter centimeters centimetre centimetres",
                "len 0.001 mm mm millimeter millimeters millimetre millimetres", "len 1609.344 mi mi mile miles", "len 0.3048 ft ft foot feet", "len 0.0254 in in inch inches",
                "len 0.9144 yd yd yard yards", "len 1852 nmi nmi",
                "mass 1 kg kg kgs kilo kilos kilogram kilograms", "mass 0.001 g g gram grams", "mass 0.000001 mg mg milligram milligrams", "mass 0.45359237 lb lb lbs pound pounds",
                "mass 0.028349523125 oz oz ounce ounces", "mass 6.35029318 st st stone stones", "mass 1000 t t tonne tonnes",
                "vol 1 l l liter liters litre litres", "vol 0.001 ml ml milliliter milliliters millilitre millilitres", "vol 3.785411784 gal gal gallon gallons",
                "vol 0.2365882365 cup cup cups", "vol 0.0147867648 tbsp tbsp tablespoon tablespoons", "vol 0.00492892159 tsp tsp teaspoon teaspoons", "vol 0.473176473 pt pt pint pints",
                "speed 1 m/s m/s mps", "speed 0.2777777778 km/h km/h kmh kph", "speed 0.44704 mph mph", "speed 0.5144444444 kn kn knot knots",
                "data 0.125 bit bit bits", "data 1 B b byte bytes", "data 1024 KB kb kib", "data 1048576 MB mb mib", "data 1073741824 GB gb gib", "data 1099511627776 TB tb tib",
                "time 0.001 ms ms millisecond milliseconds", "time 1 s s sec secs second seconds", "time 60 min min mins minute minutes", "time 3600 h h hr hrs hour hours",
                "time 86400 d d day days", "time 604800 wk wk week weeks", "time 2629800 mo mo month months", "time 31557600 yr yr yrs year years",
            };
            foreach (string line in lines)
            {
                string[] p = line.Split(' ');
                for (int i = 3; i < p.Length; i++) t[p[i]] = new Unit { Kind = p[0], Factor = double.Parse(p[1], CultureInfo.InvariantCulture), Symbol = p[2] };
            }
            return t;
        }

        static string Temp(string u)
        {
            u = u.Replace("°", "");
            if (u == "c" || u == "celsius") return "C";
            if (u == "f" || u == "fahrenheit") return "F";
            if (u == "k" || u == "kelvin") return "K";
            return null;
        }

        // 1,234.5 and 1234.5 are numbers; "1,5" is not (a decimal comma: no answer rather than 15)
        static bool Amount(string t, out double v)
        {
            v = 0;
            return Regex.IsMatch(t, @"^(\d{1,3}(,\d{3})+|\d+)(\.\d+)?$") && double.TryParse(t.Replace(",", ""), NumberStyles.Float, CultureInfo.InvariantCulture, out v);
        }

        static readonly Regex UnitAsk = new Regex(@"^(-?[\d.,]+)\s*([a-z°/]+)\s+(?:to|in|into|as)\s+([a-z°/]+)$");

        public static Answer Units(string q, IFormatProvider f)
        {
            Match m = UnitAsk.Match(q.ToLowerInvariant());
            double v;
            if (!m.Success) return null;
            string num = m.Groups[1].Value;
            bool neg = num.StartsWith("-");
            if (!Amount(neg ? num.Substring(1) : num, out v)) return null;
            if (neg) v = -v;
            string a = m.Groups[2].Value, b = m.Groups[3].Value, ta = Temp(a), tb = Temp(b);
            string from, result;
            if (ta != null && tb != null)
            {
                double c = ta == "C" ? v : ta == "F" ? (v - 32) * 5 / 9 : v - 273.15;
                double r = tb == "C" ? c : tb == "F" ? c * 9 / 5 + 32 : c + 273.15;
                from = Num(v, 2, f) + " °" + ta;
                result = Num(r, 2, f) + " °" + tb;
            }
            else
            {
                Unit ua, ub;
                if (!Table.TryGetValue(a, out ua) || !Table.TryGetValue(b, out ub) || ua.Kind != ub.Kind) return null;
                double r = v * ua.Factor / ub.Factor;
                from = Num(v, 4, f) + " " + ua.Symbol;
                result = Num(r, Math.Abs(r) < 1 ? 8 : 4, f) + " " + ub.Symbol;
            }
            return new Answer { Kind = "unit", Big = result, Sub = from };
        }

        // ---------------------------------------------------------------- the time in another city

        static readonly Dictionary<string, string> Zones = MakeZones();

        static Dictionary<string, string> MakeZones()
        {
            var z = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            Action<string, string> add = (id, names) => { foreach (string n in names.Split(',')) z[n.Trim()] = id; };
            add("Tokyo Standard Time", "tokyo,japan,osaka"); add("GMT Standard Time", "london,uk,dublin,lisbon"); add("Eastern Standard Time", "new york,nyc,toronto,miami,boston,washington");
            add("Pacific Standard Time", "los angeles,la,san francisco,seattle,vancouver"); add("Central Standard Time", "chicago,dallas,houston"); add("Mountain Standard Time", "denver");
            add("Arabian Standard Time", "dubai,abu dhabi,uae"); add("Pakistan Standard Time", "karachi,lahore,islamabad,pakistan"); add("India Standard Time", "delhi,new delhi,mumbai,kolkata,india,bangalore");
            add("Bangladesh Standard Time", "dhaka"); add("China Standard Time", "beijing,shanghai,hong kong,china"); add("Singapore Standard Time", "singapore,kuala lumpur,manila");
            add("AUS Eastern Standard Time", "sydney,melbourne,canberra"); add("New Zealand Standard Time", "auckland,wellington"); add("W. Europe Standard Time", "paris,berlin,rome,madrid,amsterdam,vienna,zurich,stockholm,oslo");
            add("Turkey Standard Time", "istanbul,ankara"); add("Russian Standard Time", "moscow"); add("Egypt Standard Time", "cairo"); add("Arab Standard Time", "riyadh,doha,kuwait,baghdad,mecca");
            add("Iran Standard Time", "tehran"); add("Afghanistan Standard Time", "kabul"); add("Central Standard Time (Mexico)", "mexico city"); add("E. South America Standard Time", "sao paulo,são paulo,rio");
            add("South Africa Standard Time", "johannesburg,cape town"); add("W. Central Africa Standard Time", "lagos"); add("E. Africa Standard Time", "nairobi,addis ababa"); add("Korea Standard Time", "seoul");
            add("SE Asia Standard Time", "bangkok,jakarta,hanoi"); add("Israel Standard Time", "jerusalem,tel aviv"); add("Greenwich Standard Time", "reykjavik,accra");
            return z;
        }

        static readonly Regex CityAsk = new Regex(@"^(?:what(?:'s| is)?\s+(?:the\s+)?)?time(?:\s+is\s+it)?\s+(?:in|at)\s+(.+?)\??$|^time\s+(.+?)\??$|^(.+?)\s+time\??$");

        public static Answer CityTime(string q) { return CityTime(q, DateTime.UtcNow); }

        public static Answer CityTime(string q, DateTime utcNow)
        {
            Match m = CityAsk.Match(q.ToLowerInvariant().Trim());
            if (!m.Success) return null;
            string city = (m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Success ? m.Groups[2].Value : m.Groups[3].Value).Trim();
            string id;
            if (!Zones.TryGetValue(city, out id)) return null;
            try
            {
                TimeZoneInfo tz = TimeZoneInfo.FindSystemTimeZoneById(id);
                DateTime there = TimeZoneInfo.ConvertTimeFromUtc(utcNow, tz), here = TimeZoneInfo.ConvertTimeFromUtc(utcNow, TimeZoneInfo.Local);
                double diff = (there - here).TotalHours;
                string rel = Math.Abs(diff) < 0.01 ? "same time as you" : Math.Abs(diff).ToString("0.##", CultureInfo.InvariantCulture) + " h " + (diff > 0 ? "ahead of" : "behind") + " you";
                string name = CultureInfo.CurrentCulture.TextInfo.ToTitleCase(city);
                return new Answer { Kind = "time", Big = there.ToString("h:mm tt", CultureInfo.InvariantCulture).ToLowerInvariant(), Sub = name + " · " + there.ToString("ddd d MMM", CultureInfo.InvariantCulture) + " · " + rel };
            }
            catch (TimeZoneNotFoundException) { return null; }
            catch (InvalidTimeZoneException) { return null; }
        }

        // ---------------------------------------------------------------- currency

        static readonly string[] Symbols = { "us$", "r$", "zł", "$", "€", "£", "¥", "₹", "₨", "₩", "₺", "₽", "฿", "₫", "₦", "₱", "₪" };
        static readonly string[] SymbolCodes = { "USD", "BRL", "PLN", "USD", "EUR", "GBP", "JPY", "INR", "PKR", "KRW", "TRY", "RUB", "THB", "VND", "NGN", "PHP", "ILS" };
        static readonly Dictionary<string, string> Names = MakeNames();
        static readonly HashSet<string> Wordish = new HashSet<string>(new[] { "ALL", "TRY", "MAD", "BAM", "TOP", "CUP", "SOS", "PEN", "PHP", "GEL", "MOP", "BOB", "RON", "NAD", "KID", "IMP" }); // codes that are also words: not alone ("try 5")

        static Dictionary<string, string> MakeNames()
        {
            var d = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string pair in ("dollar:USD dollars:USD buck:USD bucks:USD euro:EUR euros:EUR pound:GBP pounds:GBP sterling:GBP quid:GBP yen:JPY yuan:CNY rmb:CNY renminbi:CNY " +
                "rupee:PKR rupees:PKR rs:PKR pkr:PKR indian-rupee:INR indian-rupees:INR pakistani-rupee:PKR pakistani-rupees:PKR dirham:AED dirhams:AED riyal:SAR riyals:SAR " +
                "saudi-riyal:SAR qatari-riyal:QAR franc:CHF francs:CHF lira:TRY ruble:RUB rubles:RUB rouble:RUB roubles:RUB peso:MXN pesos:MXN baht:THB ringgit:MYR rand:ZAR naira:NGN shekel:ILS shekels:ILS " +
                "canadian-dollar:CAD australian-dollar:AUD aussie:AUD loonie:CAD taka:BDT dinar:KWD kuwaiti-dinar:KWD").Split(' '))
            {
                int i = pair.LastIndexOf(':');
                d[pair.Substring(0, i)] = pair.Substring(i + 1);
            }
            return d;
        }

        // "100 usd to pkr", "50€ in $", "1k gbp pkr", "$20", "usd 5 to eur", "2.5 million rupees": the amount, what it is, and what to (null: the default)
        public static bool ParseMoney(string q, out double amount, out string from, out string to)
        {
            amount = 0; from = to = null;
            string s = q.ToLowerInvariant();
            for (int i = 0; i < Symbols.Length; i++) s = s.Replace(Symbols[i], " " + SymbolCodes[i].ToLowerInvariant() + " ");
            string[] w = s.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
            bool haveAmount = false, connector = false;
            var codes = new List<string>();
            bool bare = false; // the (first) code came from a bare 3-letter word, not from a name or symbol
            for (int i = 0; i < w.Length; i++)
            {
                string t = w[i];
                Match num = Regex.Match(t, @"^(\d[\d,]*(?:\.\d+)?|\.\d+)(k|m|mn|b|bn)?$");
                if (num.Success)
                {
                    if (haveAmount) return false;
                    if (!Amount(num.Groups[1].Value, out amount)) return false;
                    string suffix = num.Groups[2].Value;
                    if (suffix == "k") amount *= 1e3; else if (suffix == "m" || suffix == "mn") amount *= 1e6; else if (suffix == "b" || suffix == "bn") amount *= 1e9;
                    haveAmount = true;
                    continue;
                }
                if (t == "thousand" || t == "million" || t == "billion") { if (!haveAmount) return false; amount *= t == "thousand" ? 1e3 : t == "million" ? 1e6 : 1e9; continue; }
                if (t == "to" || t == "in" || t == "into" || t == "as" || t == "=") { connector = true; continue; }
                string code;
                bool word = false;
                if (i + 1 < w.Length && Names.TryGetValue(t + "-" + w[i + 1], out code)) i++;
                else if (!Names.TryGetValue(t, out code))
                {
                    code = t.ToUpperInvariant();
                    if (t.Length != 3 || !Money.Known(code)) return false;
                    word = true;
                }
                if (codes.Count == 0) bare = word;
                codes.Add(code);
            }
            if (!haveAmount || codes.Count < 1 || codes.Count > 2) return false;
            from = codes[0];
            if (codes.Count == 1 && !connector && bare && Wordish.Contains(from)) return false; // ("try 5" is not lira; "5 lira" is)
            to = codes.Count == 2 ? codes[1] : from == "USD" ? "PKR" : "USD"; // (no target: dollars go to rupees, the rest to dollars)
            return from != to;
        }

        public static Answer Currency(string q, IFormatProvider f)
        {
            double amount; string from, to;
            if (!ParseMoney(q, out amount, out from, out to)) return null;
            double? v = Money.Convert(amount, from, to), one = Money.Convert(1, from, to);
            if (!v.HasValue || !one.HasValue) return null;
            return new Answer
            {
                Kind = "money", Big = Num(v.Value, Math.Abs(v.Value) < 1 ? 4 : 2, f) + " " + to,
                Sub = Num(amount, 2, f) + " " + from + " · 1 " + from + " = " + Num(one.Value, Math.Abs(one.Value) < 1 ? 6 : 4, f) + " " + to,
                Note = Money.Note(), Warn = Money.Stale()
            };
        }

        // ---------------------------------------------------------------- self-check (in --shot's list)

        public static string Check()
        {
            var inv = CultureInfo.InvariantCulture;
            Money.UseForTest(new Dictionary<string, double> { { "EUR", 1 }, { "USD", 1.1 }, { "GBP", 0.85 }, { "PKR", 300 }, { "JPY", 160 }, { "CAD", 1.5 } }, DateTime.Today, false);
            var cases = new[]
            {
                // maths
                new[] { "=25*4", "100" }, new[] { "25*4", "100" }, new[] { "25 x 4", "100" }, new[] { "2^10", "1,024" }, new[] { "100 + 10%", "110" }, new[] { "100 - 10%", "90" },
                new[] { "20% of 150", "30" }, new[] { "10 % 3", "1" }, new[] { "(1+2)*3", "9" }, new[] { "-2^2", "-4" }, new[] { "2^3^2", "512" }, new[] { "1,000 + 1", "1,001" },
                new[] { "50 * 10%", "5" }, new[] { "=7", "7" }, new[] { "1/4", "0.25" }, new[] { "10-3", "7" },
                new[] { "1/0", null }, new[] { "chrome", null }, new[] { "2024", null }, new[] { "2024-05-12", null }, new[] { "(1+2", null }, new[] { "5 +", null },
                // units
                new[] { "5 km to mi", "3.1069 mi" }, new[] { "212 f to c", "100 °C" }, new[] { "0 c in k", "273.15 °K" }, new[] { "1 gb to mb", "1,024 MB" }, new[] { "90 min to h", "1.5 h" },
                new[] { "2 h in min", "120 min" }, new[] { "1 mi in ft", "5,280 ft" }, new[] { "100 mph to km/h", "160.9344 km/h" }, new[] { "1 week to days", "7 d" }, new[] { "2 l to ml", "2,000 ml" },
                new[] { "5 kg to km", null }, new[] { "5 apples to pears", null }, new[] { "1,5 km to mi", null }, new[] { "1,5+1", null }, new[] { "1,5 eur to usd", null }, new[] { "1,500 km to mi", "932.0568 mi" },
                // currency (test rates: 1 EUR = 1.1 USD = 0.85 GBP = 300 PKR = 160 JPY = 1.5 CAD)
                new[] { "100 eur to usd", "110 USD" }, new[] { "1k gbp pkr", "352,941.18 PKR" }, new[] { "50€ in $", "55 USD" }, new[] { "$20", "5,454.55 PKR" }, new[] { "usd 5 to eur", "4.55 EUR" },
                new[] { "2.5 million jpy to eur", "15,625 EUR" }, new[] { "£10 to rupees", "3,529.41 PKR" }, new[] { "100 usd", "27,272.73 PKR" }, new[] { "50 eur", "55 USD" },
                new[] { "100 xyz to usd", null }, new[] { "50 canadian dollar", "36.67 USD" }, new[] { "20 loonie", "14.67 USD" }, new[] { "50 cad", "36.67 USD" }, new[] { "try 5", null }, new[] { "5 eur to eur", null }, new[] { "hello 5", null },
            };
            string bad = null;
            foreach (string[] c in cases)
            {
                Answer a = Try(c[0], inv);
                string got = a == null ? null : a.Big;
                if (got != c[1]) { bad = "\"" + c[0] + "\" gave " + (got ?? "nothing") + ", wanted " + (c[1] ?? "nothing"); break; }
            }
            if (bad == null)
            {
                Answer t = CityTime("time in tokyo", new DateTime(2026, 12, 12, 6, 30, 0, DateTimeKind.Utc));
                bool timeOk = t != null && t.Big == "3:30 pm" && CityTime("tokyo time", DateTime.UtcNow) != null && CityTime("time in atlantis", DateTime.UtcNow) == null && CityTime("chrome", DateTime.UtcNow) == null;
                if (!timeOk) bad = "time in a city: " + (t == null ? "nothing" : t.Big);
            }
            if (bad == null)
            {
                Answer m = Try("100 eur to usd", inv);
                if (m.Note == null || !m.Note.StartsWith("Rates from " + DateTime.Today.ToString("d MMM", inv)) || m.Warn) bad = "currency note: " + m.Note;
            }
            if (bad == null && !Money.ParseEcb("<Cube><Cube time='2026-12-11'><Cube currency='USD' rate='1.1'/><Cube currency='JPY' rate='160.5'/></Cube></Cube>").ContainsKey("JPY")) bad = "ECB parsing";
            Money.UseForTest(null, DateTime.MinValue, false); // back to the real ones
            return (bad == null ? "PASS" : "FAIL") + " Spotlight answers check (maths, units, city time, currency parsing + rates)" + (bad == null ? "" : ": " + bad);
        }
    }

    // Exchange rates: per 1 EUR. Built-in table (so it works offline from the first run), replaced by the cache file glass-rates.json
    // next to the settings, which RefreshIfDue updates at most once a day from the ECB's daily reference rates (about 30 currencies, no key)
    // and open.er-api.com (about 160, no key, covers PKR). Both are plain GETs: nothing about you is sent.
    public static class Money
    {
        const string BuiltIn = "USD 1 EUR 0.86 GBP 0.75 JPY 150 CHF 0.80 CAD 1.38 AUD 1.52 NZD 1.68 CNY 7.12 HKD 7.78 SGD 1.30 INR 88 PKR 281 BDT 122 LKR 300 NPR 141 AED 3.6725 SAR 3.75 QAR 3.64 " +
            "KWD 0.307 BHD 0.376 OMR 0.385 JOD 0.709 TRY 41 EGP 48 ZAR 17.5 NGN 1500 KES 129 MAD 9.2 BRL 5.4 MXN 18.5 ARS 1400 CLP 950 COP 4000 PEN 3.6 RUB 85 UAH 41 PLN 3.65 CZK 21 HUF 345 " +
            "RON 4.35 SEK 9.5 NOK 10.1 DKK 6.4 ISK 125 KRW 1400 THB 32.5 MYR 4.2 IDR 16300 PHP 57 VND 26000 TWD 30.5 ILS 3.4 AFN 68 IQD 1310";
        static readonly DateTime BuiltInDate = new DateTime(2026, 6, 1); // (approximate values, written for 1 Jun 2026)
        static readonly object gate = new object();
        static Dictionary<string, double> perEur;
        static DateTime asOf;
        static bool builtIn, testing;
        static DateTime fetchedUtc = DateTime.MinValue, triedUtc = DateTime.MinValue;

        static string CachePath { get { return Path.Combine(Settings.Dir, "glass-rates.json"); } }

        static void Load()
        {
            lock (gate)
            {
                if (perEur != null) return;
                try
                {
                    var d = (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(File.ReadAllText(CachePath, Encoding.UTF8));
                    var rates = new Dictionary<string, double>();
                    foreach (var kv in (Dictionary<string, object>)d["rates"]) { double r = System.Convert.ToDouble(kv.Value, CultureInfo.InvariantCulture); if (r > 0) rates[kv.Key] = r; }
                    if (rates.Count > 10 && rates.ContainsKey("USD"))
                    {
                        perEur = rates; asOf = DateTime.ParseExact((string)d["date"], "yyyy-MM-dd", CultureInfo.InvariantCulture); builtIn = false;
                        fetchedUtc = DateTime.ParseExact((string)d["fetched"], "o", CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind);
                        return;
                    }
                }
                catch { } // (no cache yet, or unreadable: the built-in table)
                string[] p = BuiltIn.Split(' ');
                var table = new Dictionary<string, double>();
                for (int i = 0; i + 1 < p.Length; i += 2) table[p[i]] = double.Parse(p[i + 1], CultureInfo.InvariantCulture);
                double eur = table["EUR"];
                perEur = table.ToDictionary(kv => kv.Key, kv => kv.Value / eur);
                asOf = BuiltInDate; builtIn = true;
            }
        }

        public static void UseForTest(Dictionary<string, double> rates, DateTime date, bool builtin)
        {
            lock (gate) { perEur = rates; asOf = date; builtIn = builtin; testing = rates != null; }
        }

        public static bool Known(string code) { Load(); lock (gate) return perEur.ContainsKey(code); }

        public static double? Convert(double amount, string from, string to)
        {
            Load();
            lock (gate)
            {
                double a, b;
                if (!perEur.TryGetValue(from, out a) || !perEur.TryGetValue(to, out b) || a == 0) return null;
                return amount / a * b;
            }
        }

        public static bool Stale() { Load(); lock (gate) return (DateTime.Today - asOf.Date).TotalDays > 7; }

        public static string Note()
        {
            Load();
            lock (gate) return (builtIn ? "Built-in rates from " : "Rates from ") + asOf.ToString("d MMM", CultureInfo.InvariantCulture) + ", updated when online";
        }

        // The ECB feed: <Cube time='2026-12-11'> then <Cube currency='USD' rate='1.1'/> ... (per 1 EUR)
        public static Dictionary<string, double> ParseEcb(string xml)
        {
            var d = new Dictionary<string, double>();
            foreach (Match m in Regex.Matches(xml, @"currency=['""]([A-Z]{3})['""]\s+rate=['""]([\d.]+)['""]"))
                { double r = double.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture); if (r > 0) d[m.Groups[1].Value] = r; }
            if (d.Count > 0) d["EUR"] = 1;
            return d;
        }

        // Called when Spotlight opens: fetches only when the cache is over a day old, and not again for an hour after a failure.
        // On a background thread; Spotlight never waits for it.
        public static void RefreshIfDue()
        {
            if (testing || !Settings.On("spotlight_rates", true)) return;
            Load();
            lock (gate)
            {
                if (!builtIn && DateTime.UtcNow - fetchedUtc < TimeSpan.FromHours(24)) return;
                if (DateTime.UtcNow - triedUtc < TimeSpan.FromHours(1)) return;
                triedUtc = DateTime.UtcNow;
            }
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    Dictionary<string, double> rates;
                    lock (gate) rates = new Dictionary<string, double>(perEur); // (what we have: one feed failing must not drop the currencies only the other carries)
                    DateTime date = DateTime.MinValue;
                    try // wide coverage first (per USD), then the ECB over it for the currencies it publishes
                    {
                        string json = Http.Get("https://open.er-api.com/v6/latest/USD", 5000);
                        var d = (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(json);
                        var per = (Dictionary<string, object>)d["rates"];
                        double eur = System.Convert.ToDouble(per["EUR"], CultureInfo.InvariantCulture);
                        if ((string)d["result"] == "success" && eur > 0)
                        {
                            foreach (var kv in per) { double r = System.Convert.ToDouble(kv.Value, CultureInfo.InvariantCulture) / eur; if (r > 0) rates[kv.Key] = r; }
                            date = new DateTime(1970, 1, 1).AddSeconds(System.Convert.ToDouble(d["time_last_update_unix"], CultureInfo.InvariantCulture)).Date;
                        }
                    }
                    catch { }
                    try
                    {
                        string xml = Http.Get("https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml", 5000);
                        Dictionary<string, double> ecb = ParseEcb(xml);
                        Match day = Regex.Match(xml, @"time=['""](\d{4}-\d{2}-\d{2})['""]");
                        if (ecb.Count > 10 && day.Success) { foreach (var kv in ecb) rates[kv.Key] = kv.Value; date = DateTime.ParseExact(day.Groups[1].Value, "yyyy-MM-dd", CultureInfo.InvariantCulture); }
                    }
                    catch { }
                    if (rates.Count < 10 || !rates.ContainsKey("USD") || date == DateTime.MinValue) { Log.Write("exchange rates: not updated (offline?)"); return; }
                    lock (gate) { if (testing) return; perEur = rates; asOf = date; builtIn = false; fetchedUtc = DateTime.UtcNow; } // (a self-check owns the table now)
                    var json2 = new JavaScriptSerializer().Serialize(new Dictionary<string, object> { { "date", date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture) }, { "fetched", fetchedUtc.ToString("o", CultureInfo.InvariantCulture) }, { "base", "EUR" }, { "rates", rates } });
                    string tmp = CachePath + ".tmp";
                    File.WriteAllText(tmp, json2, Encoding.UTF8);
                    if (File.Exists(CachePath)) File.Replace(tmp, CachePath, null); else File.Move(tmp, CachePath);
                    Log.Write("exchange rates updated (" + rates.Count + " currencies)");
                }
                catch (Exception e) { Log.Write("exchange rates: " + e.GetType().Name); }
            });
        }
    }
}
