// Spotlight's online answers and extra rows, like macOS: currency ("100 usd to pkr", "$20", "1000 pkr"),
// definitions ("define serendipity", "meaning of X"), "Open github.com" and the last row "Search the web".
// Network calls run on Spotlight's background thread with short timeouts; rates and definitions are cached.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace Glass
{
    public static partial class Actions
    {
        // ---------------------------------------------------------- currency

        static readonly Dictionary<string, string> MoneyNames = MoneyMap();

        static Dictionary<string, string> MoneyMap()
        {
            var d = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            // shortcut: common ISO codes only (no "all", "try", "cup": English words); add codes here if one is missing
            foreach (string c in "usd eur gbp pkr aed sar inr cny jpy cad aud chf nzd sek nok dkk sgd hkd krw myr thb idr php bdt lkr npr afn irr iqd kwd qar omr bhd jod egp zar ngn kes brl mxn rub uah pln czk huf ron ils".Split(' '))
                d[c] = c.ToUpperInvariant();
            foreach (string pair in "$:USD dollar:USD dollars:USD bucks:USD €:EUR euro:EUR euros:EUR £:GBP ¥:JPY yen:JPY yuan:CNY ₹:INR ₨:PKR rs:PKR rupee:PKR rupees:PKR dirham:AED dirhams:AED riyal:SAR riyals:SAR".Split(' '))
            {
                int i = pair.LastIndexOf(':');
                d[pair.Substring(0, i)] = pair.Substring(i + 1);
            }
            return d;
        }

        // "100 usd to pkr", "50 eur in aed", "$20", "20k rupees", "usd 5": without a target, USD goes to PKR and the rest to USD
        public static bool ParseMoney(string q, out double amount, out string from, out string to)
        {
            amount = 0; from = to = null;
            Match m = Regex.Match(q.Trim().ToLowerInvariant(), @"^([^\d\s.,+\-]+)?\s*(\d[\d,]*(?:\.\d+)?)\s*(?:(k|m)\b)?\s*([^\d\s]+)?(?:\s+(?:to|in|into|as)\s+(\S+))?$");
            if (!m.Success) return false;
            string pre = m.Groups[1].Value, post = m.Groups[4].Value, target = m.Groups[5].Value;
            if ((pre.Length > 0) == (post.Length > 0) || !MoneyNames.TryGetValue(pre + post, out from)) return false;
            if (target.Length > 0) { if (!MoneyNames.TryGetValue(target, out to)) return false; }
            else to = from == "USD" ? "PKR" : "USD";
            if (to == from || !double.TryParse(m.Groups[2].Value.Replace(",", ""), NumberStyles.Float, CultureInfo.InvariantCulture, out amount)) return false;
            if (m.Groups[3].Value == "k") amount *= 1e3; else if (m.Groups[3].Value == "m") amount *= 1e6;
            return true;
        }

        static volatile Tuple<DateTime, Dictionary<string, object>> rates; // when fetched, units per 1 USD
        static DateTime ratesTried, defineFailed;
        static readonly object fetching = new object();

        // fetch false: only what's cached (the UI thread); true: may wait on the network (~2.5 s; longer if the DNS lookup hangs)
        static Dictionary<string, object> Rates(bool fetch)
        {
            var r = rates;
            if (r != null && DateTime.UtcNow - r.Item1 < TimeSpan.FromHours(6)) return r.Item2;
            if (!fetch) return null;
            lock (fetching)
            {
                if (rates != r) return Rates(false); // another search just fetched them
                if (DateTime.UtcNow - ratesTried < TimeSpan.FromMinutes(1)) return null; // offline: don't wait again on every key
                ratesTried = DateTime.UtcNow;
                try
                {
                    var d = (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(Get("https://open.er-api.com/v6/latest/USD"));
                    if ((string)d["result"] == "success") rates = Tuple.Create(DateTime.UtcNow, (Dictionary<string, object>)d["rates"]);
                }
                catch { }
                return Rates(false);
            }
        }

        static Hit MoneyAnswer(string q, bool fetch)
        {
            double amount; string from, to;
            if (!ParseMoney(q, out amount, out from, out to)) return null;
            Dictionary<string, object> r = Rates(fetch);
            object a, b;
            if (r == null || !r.TryGetValue(from, out a) || !r.TryGetValue(to, out b)) return null;
            double v = amount / System.Convert.ToDouble(a, CultureInfo.InvariantCulture) * System.Convert.ToDouble(b, CultureInfo.InvariantCulture);
            string result = Math.Round(v, v < 1 ? 4 : 2).ToString("#,0.####", CultureInfo.CurrentCulture) + " " + to;
            return new Hit { Name = "= " + result, Detail = amount.ToString("#,0.##", CultureInfo.CurrentCulture) + " " + from + " · Enter copies it", Glyph = "", Score = 1000, Run = () => System.Windows.Clipboard.SetText(result) };
        }

        // ---------------------------------------------------------- definitions

        public static string ParseDefine(string q)
        {
            string s = q.Trim().ToLowerInvariant();
            Match m = Regex.Match(s, @"^(?:define|definition of|meaning of|what does)\s+([a-z][a-z'\-]*(?: [a-z][a-z'\-]*){0,2}?)(?:\s+mean)?\??$");
            if (!m.Success) m = Regex.Match(s, @"^([a-z][a-z'\-]*)\s+(?:meaning|definition)$");
            return m.Success ? m.Groups[1].Value : null;
        }

        static readonly Dictionary<string, Hit> defined = new Dictionary<string, Hit>(); // null: the dictionary has no such word

        static Hit DefineAnswer(string q, bool fetch)
        {
            string word = ParseDefine(q);
            if (word == null) return null;
            Hit h;
            lock (defined) if (defined.TryGetValue(word, out h) || !fetch) return h;
            if (DateTime.UtcNow - defineFailed < TimeSpan.FromMinutes(1)) return null; // offline: don't wait again on every key
            string body = Get("https://api.dictionaryapi.dev/api/v2/entries/en/" + Uri.EscapeDataString(word));
            if (body == null) { defineFailed = DateTime.UtcNow; return null; } // offline: ask again in a minute
            try
            {
                var entry = (Dictionary<string, object>)((object[])new JavaScriptSerializer().DeserializeObject(body))[0];
                var meaning = (Dictionary<string, object>)((object[])entry["meanings"])[0];
                string def = (string)((Dictionary<string, object>)((object[])meaning["definitions"])[0])["definition"];
                h = new Hit
                {
                    Name = def, Detail = word + " · " + meaning["partOfSpeech"] + " · Enter: dictionary", Glyph = "", Score = 1000,
                    Run = () => Catalog.Open("https://www.merriam-webster.com/dictionary/" + Uri.EscapeDataString(word))
                };
            }
            catch { } // "" (not found) or an unexpected shape: no answer
            lock (defined) { if (defined.Count > 200) defined.Clear(); defined[word] = h; }
            return h;
        }

        // ---------------------------------------------------------- online answers, URL and web rows

        public static bool WantsOnline(string q)
        {
            double a; string f, t;
            return ParseMoney(q, out a, out f, out t) || ParseDefine(q) != null;
        }

        // fetch false: cached answers only (safe on the UI thread); true: off the UI thread only
        public static Hit OnlineAnswer(string q, bool fetch) { return MoneyAnswer(q, fetch) ?? DefineAnswer(q, fetch); }

        static readonly HashSet<string> Tlds = new HashSet<string>("com net org io dev ai app co pk ae uk us me info edu gov tv gg xyz in de fr ca au jp eu ru ch nl se it es br ly so to fm cc site online store tech news blog page cloud".Split(' '));

        // "github.com", "www.x.org/a", "https://…": the address to open; file names like "readme.md" or "glass.exe" aren't
        public static string AsUrl(string q)
        {
            q = q.Trim();
            if (q.Length == 0 || q.IndexOf(' ') >= 0) return null;
            if (Regex.IsMatch(q, @"^https?://\S+$", RegexOptions.IgnoreCase)) return q;
            Match m = Regex.Match(q.ToLowerInvariant(), @"^(www\.)?(?:[a-z0-9-]+\.)+([a-z]{2,})(?::\d+)?(?:/\S*)?$");
            if (!m.Success || (m.Groups[1].Length == 0 && !Tlds.Contains(m.Groups[2].Value))) return null;
            return "https://" + q;
        }

        public static Hit UrlHit(string q)
        {
            string url = AsUrl(q);
            return url == null ? null : new Hit { Name = "Open " + q.Trim(), Detail = "Website", Glyph = "", Score = 900, Run = () => Catalog.Open(url) };
        }

        public static Hit WebHit(string q)
        {
            return new Hit { Name = "Search the web for “" + q + "”", Detail = "Google", Glyph = "", Run = () => Catalog.Open("https://www.google.com/search?q=" + Uri.EscapeDataString(q)) };
        }

        // The body, "" for 404 (not found), null when offline or slow
        static string Get(string url)
        {
            try
            {
                ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; // TLS 1.2
                var req = (HttpWebRequest)WebRequest.Create(url);
                req.Timeout = req.ReadWriteTimeout = 2500;
                req.UserAgent = "Glass desktop";
                using (var res = req.GetResponse()) using (var r = new StreamReader(res.GetResponseStream(), Encoding.UTF8)) return r.ReadToEnd();
            }
            catch (WebException e)
            {
                var res = e.Response as HttpWebResponse;
                return res != null && res.StatusCode == HttpStatusCode.NotFound ? "" : null;
            }
            catch { return null; }
        }

        // Pure self-check of the parsing above (no network)
        public static string PlusCheck()
        {
            var fails = new List<string>();
            double a; string f, t;
            Func<string, double, string, string, bool> money = (q, amt, from, to) => ParseMoney(q, out a, out f, out t) && a == amt && f == from && t == to;
            Func<string, bool> notMoney = q => !ParseMoney(q, out a, out f, out t);
            foreach (var c in new[]
            {
                Tuple.Create(money("100 usd to pkr", 100, "USD", "PKR"), "100 usd to pkr"),
                Tuple.Create(money("50 EUR in aed", 50, "EUR", "AED"), "50 eur in aed"),
                Tuple.Create(money("$20", 20, "USD", "PKR"), "$20"),
                Tuple.Create(money("20$ to eur", 20, "USD", "EUR"), "20$ to eur"),
                Tuple.Create(money("1,000 pkr", 1000, "PKR", "USD"), "1000 pkr"),
                Tuple.Create(money("20k rupees", 20000, "PKR", "USD"), "20k rupees"),
                Tuple.Create(money("usd 5.5", 5.5, "USD", "PKR"), "usd 5.5"),
                Tuple.Create(notMoney("5 km to mi") && notMoney("2024") && notMoney("1 gb in mb") && notMoney("12*7") && notMoney("chrome")
                    && notMoney("100 usd to xyz") && notMoney("$5 usd") && notMoney("5 usd to usd"), "not money"),
                Tuple.Create(ParseDefine("define serendipity") == "serendipity" && ParseDefine("Meaning of life") == "life"
                    && ParseDefine("what does ubiquitous mean?") == "ubiquitous" && ParseDefine("define ad hoc") == "ad hoc"
                    && ParseDefine("serendipity meaning") == "serendipity" && ParseDefine("chrome") == null && ParseDefine("define") == null, "define"),
                Tuple.Create(AsUrl("github.com") == "https://github.com" && AsUrl("https://x.ai/a?b=1") == "https://x.ai/a?b=1" && AsUrl("www.example.zz") == "https://www.example.zz"
                    && AsUrl("docs.python.org/3/") == "https://docs.python.org/3/" && AsUrl("readme.md") == null && AsUrl("glass.exe") == null
                    && AsUrl("5.5") == null && AsUrl("hello world.com") == null, "urls"),
            })
                if (!c.Item1) fails.Add(c.Item2);
            return fails.Count == 0 ? "PASS Spotlight currency/define/url parsing" : "FAIL Spotlight parsing: " + string.Join(", ", fails);
        }
    }
}
