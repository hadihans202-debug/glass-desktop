// Where lyrics come from (owner-approved 2026-12-12). Asked in order, stopping at the first SYNCED answer, else keeping the
// first plain one: LRCLIB, NetEase, Megalobiz, Lrcmux (relays Musixmatch and others), Genius (plain text only).
// Endpoints as in Wilooper/Lyrica (MIT) and the syncedlyrics library, reimplemented here; no borrowed cookies or tokens.
// Only the song's title, artist and length leave the PC. Each source: 4 s, off the UI thread, a switch in Settings
// (lyrics_src_<id>), and a day off after it fails (HTTP error, timeout or a page it can't read) instead of slowing every song.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace Glass
{
    static class LyricSources
    {
        public static readonly string[] All = { "lrclib", "netease", "megalobiz", "lrcmux", "genius" };
        const string UA = "Glass desktop (lyrics in a menu bar widget)";
        const int Timeout = 4000;

        public static string Name(string id)
        {
            switch (id) { case "lrclib": return "LRCLIB"; case "netease": return "NetEase"; case "megalobiz": return "Megalobiz"; case "lrcmux": return "Lrcmux"; default: return "Genius"; }
        }
        public static string About(string id)
        {
            switch (id) { case "lrcmux": return "Synced (relays Musixmatch and others)"; case "genius": return "Plain text only, asked last"; default: return "Synced"; }
        }

        // One answer: Lrc = synced LRC text, else Plain = the words without timing
        public class Hit { public string Lrc, Plain; }

        // null = this source has none for the song; throws when it couldn't be asked (offline, HTTP error, a page it can't read)
        public static Hit Ask(string id, string title, string artist, int secs)
        {
            string q = Uri.EscapeDataString(title), a = Uri.EscapeDataString(artist);
            switch (id)
            {
                case "lrclib": return Lrclib(Get("https://lrclib.net/api/get?track_name=" + q + "&artist_name=" + a + "&duration=" + secs));
                case "netease":
                    {
                        string song = NeteasePick(Get("https://music.163.com/api/search/pc?s=" + Uri.EscapeDataString(title + " " + artist) + "&type=1&limit=10&offset=0"), title, artist, secs);
                        return song == null ? null : Netease(Get("https://music.163.com/api/song/lyric?id=" + song + "&lv=1"));
                    }
                case "megalobiz":
                    {
                        string href = MegalobizPick(Get("https://www.megalobiz.com/search/all?qry=" + Uri.EscapeDataString(artist + " " + title).Replace("%20", "+")), title, artist, secs);
                        return href == null ? null : Megalobiz(Get("https://www.megalobiz.com" + href), href);
                    }
                case "lrcmux": return Lrcmux(Get("https://api.lrcmux.dev/get?artist=" + a + "&title=" + q + "&format=json&level=line"), secs);
                case "genius":
                    {
                        string url = GeniusPick(Get("https://genius.com/api/search/multi?q=" + Uri.EscapeDataString(title + " " + artist)), title, artist);
                        return url == null ? null : Genius(Get(url));
                    }
            }
            return null;
        }

        // The page, or null when the source answers 404 (= it has none)
        static string Get(string url)
        {
            try { return Http.Get(url, Timeout, UA); }
            catch (WebException e)
            {
                var r = e.Response as HttpWebResponse;
                if (r != null && r.StatusCode == HttpStatusCode.NotFound) return null;
                throw;
            }
        }

        static Dictionary<string, object> Json(string s) { return new JavaScriptSerializer { MaxJsonLength = 8 << 20 }.Deserialize<Dictionary<string, object>>(s); }
        static object At(object o, params string[] path)
        {
            foreach (string k in path) { var d = o as Dictionary<string, object>; if (d == null || !d.TryGetValue(k, out o)) return null; }
            return o;
        }
        static double Num(object o) { return o is int ? (int)o : o is decimal ? (double)(decimal)o : o is double ? (double)o : o is long ? (long)o : double.NaN; }
        // The source's length (seconds) is within 3 s of the song's, or it gave none
        static bool Fits(double theirs, int secs) { return double.IsNaN(theirs) || theirs <= 0 || secs <= 0 || Math.Abs(theirs - secs) <= 3; }

        // Lowercase words, without "(feat. ...)" / "[...]" / punctuation, for matching titles and artists between sites
        internal static string[] Words(string s)
        {
            s = Regex.Replace((s ?? "").ToLowerInvariant(), @"[\(\[](feat|ft|with)\.?\s[^\)\]]*[\)\]]", " ");
            return Regex.Split(Regex.Replace(s, @"[^\p{L}\p{N}]+", " ").Trim(), @"\s+").Where(w => w.Length > 0).ToArray();
        }
        // The song's own title without a trailing " - Remastered 2011" / " - Live ..." / " - Radio Edit" / " - 2009 Version" (Spotify's
        // way): the sites list the song without it (only the song's title: on the site's side it would also cut the artist after it)
        internal static string Bare(string title)
        {
            return Regex.Replace(title ?? "", @"\s[-\u2013\u2014]\s[^-\u2013\u2014]*\b(remaster(ed)?|live|edit|remix|mix|version|mono|stereo|acoustic|\d{4})\b[^-\u2013\u2014]*$", "", RegexOptions.IgnoreCase);
        }

        // Every word of the title, and one of the artist's (when it has any), is in what the site shows
        static bool Same(string shown, string title, string artist)
        {
            var have = new HashSet<string>(Words(shown));
            string[] t = Words(Bare(title)), ar = Words(artist);
            return t.Length > 0 && t.All(have.Contains) && (ar.Length == 0 || ar.Any(have.Contains));
        }

        static Hit Found(string lrc, string plain)
        {
            if (Lyrics.Parse(lrc) != null) return new Hit { Lrc = lrc };
            plain = (plain ?? "").Trim();
            return plain.Length > 0 ? new Hit { Plain = plain } : null;
        }

        // LRCLIB /api/get: {"syncedLyrics": "[00:01.00] ...", "plainLyrics": "...", "instrumental": false}
        internal static Hit Lrclib(string json)
        {
            if (json == null) return null;
            var d = Json(json);
            return Found(At(d, "syncedLyrics") as string, At(d, "plainLyrics") as string);
        }

        // NetEase search: {"result":{"songs":[{"id":1,"name":"...","artists":[{"name":"..."}],"duration":200040}]}} (duration in ms)
        internal static string NeteasePick(string json, string title, string artist, int secs)
        {
            if (json == null) return null;
            var d = Json(json);
            object code = At(d, "code");
            if (code != null && Num(code) != 200) throw new WebException("NetEase code " + code); // (e.g. -462: it wants a phone check: a day off)
            var songs = At(d, "result", "songs") as System.Collections.ArrayList;
            if (songs == null) return null;
            foreach (object s in songs)
            {
                var artists = At(s, "artists") as System.Collections.ArrayList;
                string by = artists == null ? "" : string.Join(" ", artists.Cast<object>().Select(x => At(x, "name") as string ?? ""));
                if (Same(At(s, "name") + " " + by, title, artist) && Fits(Num(At(s, "duration")) / 1000, secs)) return Convert.ToString(At(s, "id"), CultureInfo.InvariantCulture);
            }
            return null;
        }
        // NetEase lyric: {"lrc":{"lyric":"[00:12.34]words\n..."},"nolyric":true?}
        internal static Hit Netease(string json)
        {
            if (json == null) return null;
            var d = Json(json);
            string lrc = At(d, "lrc", "lyric") as string;
            return Found(lrc, lrc == null ? null : Regex.Replace(lrc, @"\[[^\]]*\]", ""));
        }

        // Megalobiz search page: links <a href="/lrc/maker/Title-by-Artist.123">Title by Artist ... [03:20.00]</a>
        internal static string MegalobizPick(string html, string title, string artist, int secs)
        {
            if (html == null) return null;
            foreach (Match m in Regex.Matches(html, @"<a[^>]*href=""(/lrc/maker/[^""]+)""[^>]*>(.*?)</a>", RegexOptions.Singleline))
            {
                string text = WebUtility.HtmlDecode(Regex.Replace(m.Groups[2].Value, "<[^>]+>", " "));
                var len = Regex.Match(text, @"\[(\d+):(\d+(?:\.\d+)?)\]");
                double theirs = len.Success ? int.Parse(len.Groups[1].Value) * 60 + double.Parse(len.Groups[2].Value, CultureInfo.InvariantCulture) : double.NaN;
                if (Same(text, title, artist) && Fits(theirs, secs)) return m.Groups[1].Value;
            }
            return null;
        }
        // Megalobiz song page: <div id="lrc_<id>_details">[00:01.00] ...<br>...</div>
        internal static Hit Megalobiz(string html, string href)
        {
            if (html == null) return null;
            string id = href.Substring(href.LastIndexOf('.') + 1);
            var m = Regex.Match(html, @"<div[^>]*id=""lrc_" + Regex.Escape(id) + @"_details""[^>]*>(.*?)</div>", RegexOptions.Singleline);
            if (!m.Success) throw new InvalidDataException("Megalobiz page changed"); // (a day off)
            string lrc = WebUtility.HtmlDecode(Regex.Replace(Regex.Replace(m.Groups[1].Value, @"<br\s*/?>", "\n"), "<[^>]+>", ""));
            return Found(lrc, Regex.Replace(lrc, @"\[[^\]]*\]", ""));
        }

        // Lrcmux /get: {"track":{"duration":200},"meta":{"level":"line"},"lines":[{"text":"...","start":14075}]} (start in ms)
        internal static Hit Lrcmux(string json, int secs)
        {
            if (json == null) return null;
            var d = Json(json);
            if (!Fits(Num(At(d, "track", "duration")), secs)) return null;
            var lines = At(d, "lines") as System.Collections.ArrayList;
            if (lines == null || lines.Count == 0) return null;
            var lrc = new StringBuilder(); var plain = new StringBuilder();
            foreach (object l in lines)
            {
                string text = (At(l, "text") as string ?? "").Trim();
                double ms = Num(At(l, "start"));
                plain.AppendLine(text);
                if (!double.IsNaN(ms)) lrc.AppendLine(Stamp(TimeSpan.FromMilliseconds(ms)) + text);
            }
            return Found(lrc.ToString(), plain.ToString());
        }

        // Genius search: {"response":{"sections":[{"type":"song","hits":[{"result":{"url":"...","title":"...","primary_artist":{"name":"..."}}}]}]}}
        internal static string GeniusPick(string json, string title, string artist)
        {
            if (json == null) return null;
            var sections = At(Json(json), "response", "sections") as System.Collections.ArrayList;
            if (sections == null) throw new InvalidDataException("Genius search changed");
            foreach (object s in sections)
            {
                if (At(s, "type") as string != "song") continue;
                var hits = At(s, "hits") as System.Collections.ArrayList;
                if (hits != null) foreach (object h in hits)
                    {
                        string url = At(h, "result", "url") as string;
                        if (url != null && url.StartsWith("https://genius.com/") && Same(At(h, "result", "title") + " " + At(h, "result", "primary_artist", "name"), title, artist)) return url;
                    }
            }
            return null;
        }
        // Genius song page: one or more <div data-lyrics-container="true"> blocks; [Verse] headers are dropped later
        internal static Hit Genius(string html)
        {
            if (html == null) return null;
            var parts = new List<string>();
            foreach (Match m in Regex.Matches(html, @"<div[^>]*\bdata-lyrics-container=""true""[^>]*>"))
            {
                string inner = Inner(html, m.Index + m.Length, "div");
                for (Match x; (x = Regex.Match(inner, @"<(\w+)[^>]*\bdata-exclude-from-selection=""true""[^>]*>")).Success; ) // (the "you might also like" bits)
                {
                    string rest = Inner(inner, x.Index + x.Length, x.Groups[1].Value);
                    int end = x.Index + x.Length + rest.Length;
                    end = inner.IndexOf('>', Math.Min(end, inner.Length - 1)) + 1;
                    inner = inner.Remove(x.Index, Math.Max(end, x.Index + x.Length) - x.Index);
                }
                parts.Add(WebUtility.HtmlDecode(Regex.Replace(Regex.Replace(inner, @"<br\s*/?>", "\n"), "<[^>]+>", "")).Trim());
            }
            if (parts.Count == 0) throw new InvalidDataException("Genius page changed");
            string text = Regex.Replace(string.Join("\n\n", parts), @"^\d+\s+Contributors?.*?Lyrics\n", "", RegexOptions.Singleline);
            text = Regex.Replace(Regex.Replace(text, @"\d*\s*Embed\s*$", ""), "[  -​　﻿]", " ");
            text = Regex.Replace(text, @"\n{3,}", "\n\n").Trim();
            return text.Split((char[])null, StringSplitOptions.RemoveEmptyEntries).Length < 5 ? null : new Hit { Plain = text };
        }
        // What's between an opening tag (ending at 'from') and its own closing tag, counting nested ones of the same name
        static string Inner(string s, int from, string tag)
        {
            int depth = 1;
            foreach (Match m in new Regex(@"<(/?)" + tag + @"\b", RegexOptions.IgnoreCase).Matches(s, from))
                if ((depth += m.Groups[1].Value == "/" ? -1 : 1) == 0) return s.Substring(from, m.Index - from);
            return s.Substring(from);
        }

        internal static string Stamp(TimeSpan t) { return string.Format(CultureInfo.InvariantCulture, "[{0:00}:{1:00.00}] ", (int)t.TotalMinutes, t.TotalSeconds % 60); }

        // Plain words shown in time: no timing is published, so the lines are spread over the song by their length.
        // shortcut: a guess, off by seconds in songs with long solos; synced sources come first and right-click shifts it
        internal static string Spread(string plain, int secs)
        {
            var lines = plain.Replace("\r", "").Split('\n').Select(l => l.Trim()).Where(l => !Regex.IsMatch(l, @"^\[.*\]$")).ToList();
            while (lines.Count > 0 && lines[0] == "") lines.RemoveAt(0);
            double total = lines.Sum(l => l.Length + 12), t = secs * 0.06, span = secs * 0.88;
            var sb = new StringBuilder();
            foreach (string l in lines) { sb.AppendLine(Stamp(TimeSpan.FromSeconds(t)) + l); t += span * (l.Length + 12) / total; }
            return sb.ToString();
        }

        // Offline: each source's reader on a saved sample of its answer (Settings > the --shot self-checks)
        public static string Check()
        {
            var bad = new List<string>();
            Func<Hit, bool> synced = h => h != null && h.Lrc != null && Lyrics.Parse(h.Lrc).Count >= 2;
            if (!synced(Lrclib("{\"id\":1,\"duration\":200.0,\"instrumental\":false,\"plainLyrics\":\"one\\ntwo\",\"syncedLyrics\":\"[00:01.50] one\\n[00:04.00] two\"}"))) bad.Add("lrclib");
            var lp = Lrclib("{\"plainLyrics\":\"one\\ntwo\",\"syncedLyrics\":null}");
            if (lp == null || lp.Lrc != null || lp.Plain != "one\ntwo" || Lrclib("{\"instrumental\":true,\"plainLyrics\":null,\"syncedLyrics\":null}") != null) bad.Add("lrclib plain");
            string ne = "{\"result\":{\"songs\":[{\"id\":11,\"name\":\"Blinding Lights\",\"artists\":[{\"name\":\"Someone Else\"}],\"duration\":200040}," +
                        "{\"id\":12,\"name\":\"Blinding Lights (Remix)\",\"artists\":[{\"name\":\"The Weeknd\"}],\"duration\":260000}," +
                        "{\"id\":13,\"name\":\"Blinding Lights\",\"artists\":[{\"name\":\"The Weeknd\"}],\"duration\":200040}]},\"code\":200}";
            if (NeteasePick(ne, "Blinding Lights", "The Weeknd", 200) != "13") bad.Add("netease search (artist, length)");
            bool threw = false; try { NeteasePick("{\"code\":-462,\"data\":{}}", "a", "b", 1); } catch (WebException) { threw = true; }
            if (!threw) bad.Add("netease refusal");
            if (!synced(Netease("{\"lrc\":{\"version\":3,\"lyric\":\"[00:00.000] by : x\\n[00:12.340]one\\n[00:15.000]two\\n\"},\"code\":200}"))) bad.Add("netease lyric");
            string mz = "<a class=\"entity_name\" href=\"/lrc/maker/Other-Song.1\">Other Song by The Weeknd [03:20.00]</a>" +
                        "<a class=\"entity_name\" href=\"/lrc/maker/Blinding-Lights-by-The-Weeknd.4242\"><span>Blinding Lights</span> by The Weeknd ( lyrics ) [03:20.15]</a>";
            if (MegalobizPick(mz, "Blinding Lights", "The Weeknd", 200) != "/lrc/maker/Blinding-Lights-by-The-Weeknd.4242" || MegalobizPick(mz, "Blinding Lights", "The Weeknd", 260) != null) bad.Add("megalobiz search");
            if (!synced(Megalobiz("<div class=\"lyrics_details\" id=\"lrc_4242_details\">[ar:The Weeknd]<br>[00:14.07] Yeah<br />[00:27.67] I&#39;ve been tryna call</div>", "/lrc/maker/x.4242"))) bad.Add("megalobiz page");
            var mx = Lrcmux("{\"track\":{\"title\":\"Blinding Lights\",\"artist\":\"The Weeknd\",\"duration\":200},\"meta\":{\"level\":\"line\"},\"lines\":[{\"text\":\"Yeah\",\"start\":14075,\"end\":14252},{\"text\":\"I've been tryna call\",\"start\":27672,\"end\":28824}]}", 200);
            if (!synced(mx) || Lyrics.Parse(mx.Lrc)[1].At != TimeSpan.FromMilliseconds(27670) || Lrcmux("{\"track\":{\"duration\":260},\"lines\":[{\"text\":\"x\",\"start\":1}]}", 200) != null) bad.Add("lrcmux");
            string gs = "{\"meta\":{\"status\":200},\"response\":{\"sections\":[{\"type\":\"top_hit\",\"hits\":[]},{\"type\":\"song\",\"hits\":[{\"type\":\"song\",\"result\":{\"title\":\"Blinding Lights\",\"url\":\"https://genius.com/The-weeknd-blinding-lights-lyrics\",\"primary_artist\":{\"name\":\"The Weeknd\"}}}]}]}}";
            if (GeniusPick(gs, "Blinding Lights", "The Weeknd") != "https://genius.com/The-weeknd-blinding-lights-lyrics" || GeniusPick(gs, "Save Your Tears", "The Weeknd") != null) bad.Add("genius search");
            var g = Genius("<div data-lyrics-container=\"true\" class=\"Lyrics\"><div data-exclude-from-selection=\"true\"><div>12 Contributors</div>Ad</div>[Verse 1]<br>I&#x27;ve been tryna call<br><a href=\"#\"><span>I&#x27;ve been on my own for long enough</span></a><br>Maybe you can show me how to love, maybe</div>" +
                           "<div data-lyrics-container=\"true\">[Chorus]<br>I said, ooh, I&#x27;m blinded by the lights</div>");
            if (g == null || g.Lrc != null || g.Plain.Contains("Contributors") || g.Plain.Contains("Ad\n") || !g.Plain.Contains("I've been on my own for long enough") || !g.Plain.Contains("\n\n[Chorus]")) bad.Add("genius page");
            var sp = Lyrics.Parse(Spread("[Verse 1]\nOne line\nTwo line\n\nThree", 100));
            if (sp == null || sp.Count != 4 || sp[0].Text != "One line" || sp[0].At != TimeSpan.FromSeconds(6) || sp[3].At >= TimeSpan.FromSeconds(95)) bad.Add("plain spread");
            if (!Same("Blinding Lights (feat. X) The Weeknd", "Blinding Lights", "The Weeknd") || Same("Blinding", "Blinding Lights", "The Weeknd")) bad.Add("matching");
            if (!Same("Here Comes the Sun The Beatles", "Here Comes the Sun - Remastered 2009", "The Beatles") || !Same("Wonderwall Oasis", "Wonderwall - Live at Knebworth", "Oasis")
                || !Same("Self Control Frank Ocean", "Self Control", "Frank Ocean") || Bare("Rock - Paper") != "Rock - Paper" || !Same("Here Comes the Sun - Remastered 2009 The Beatles", "Here Comes the Sun - Remastered 2009", "The Beatles")) bad.Add("remaster / live titles");
            return (bad.Count == 0 ? "PASS" : "FAIL") + " lyric sources (saved samples: LRCLIB, NetEase, Megalobiz, Lrcmux, Genius; matching, plain spread)" + (bad.Count == 0 ? "" : ": " + string.Join(", ", bad));
        }

        // Live, on request (GLASS_PERF_LYRICS=1 Glass.exe --perf <dir>): asks every source (switches and day-offs ignored, nothing cached)
        // for two well-known songs and writes which answer from this PC to <dir>\lyric-probe.txt
        public static void Probe(string dir)
        {
            var report = new StringBuilder();
            foreach (var song in new[] { new { T = "Blinding Lights", A = "The Weeknd", S = 200 }, new { T = "Bohemian Rhapsody", A = "Queen", S = 355 } })
                foreach (string id in All)
                {
                    var sw = System.Diagnostics.Stopwatch.StartNew();
                    string got;
                    try
                    {
                        Hit h = Ask(id, song.T, song.A, song.S);
                        got = h == null ? "none for this song" : h.Lrc != null ? "SYNCED, " + Lyrics.Parse(h.Lrc).Count + " lines" : "plain, " + h.Plain.Split('\n').Length + " lines";
                    }
                    catch (Exception e) { got = "FAILED: " + e.Message; }
                    report.AppendLine(string.Format("{0,-10} {1,-18} {2,6} ms  {3}", Name(id), song.T, sw.ElapsedMilliseconds, got));
                }
            Directory.CreateDirectory(dir);
            File.WriteAllText(Path.Combine(dir, "lyric-probe.txt"), report.ToString());
        }
    }
}
