// Spotlight's online answers and extra rows, like macOS: definitions ("define serendipity", "meaning of X"), "Open github.com" and the last row "Search the web".
// Network calls run on Spotlight's background thread with short timeouts; definitions are cached.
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
        static DateTime defineFailed;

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

        public static bool WantsOnline(string q) { return ParseDefine(q) != null; }

        // fetch false: cached answers only (safe on the UI thread); true: off the UI thread only
        public static Hit OnlineAnswer(string q, bool fetch) { return DefineAnswer(q, fetch); }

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
            try { return Http.Get(url, 2500); }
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
            foreach (var c in new[]
            {
                Tuple.Create(ParseDefine("define serendipity") == "serendipity" && ParseDefine("Meaning of life") == "life"
                    && ParseDefine("what does ubiquitous mean?") == "ubiquitous" && ParseDefine("define ad hoc") == "ad hoc"
                    && ParseDefine("serendipity meaning") == "serendipity" && ParseDefine("chrome") == null && ParseDefine("define") == null, "define"),
                Tuple.Create(AsUrl("github.com") == "https://github.com" && AsUrl("https://x.ai/a?b=1") == "https://x.ai/a?b=1" && AsUrl("www.example.zz") == "https://www.example.zz"
                    && AsUrl("docs.python.org/3/") == "https://docs.python.org/3/" && AsUrl("readme.md") == null && AsUrl("glass.exe") == null
                    && AsUrl("5.5") == null && AsUrl("hello world.com") == null, "urls"),
            })
                if (!c.Item1) fails.Add(c.Item2);
            return fails.Count == 0 ? "PASS Spotlight define/url parsing" : "FAIL Spotlight parsing: " + string.Join(", ", fails);
        }
    }
}
