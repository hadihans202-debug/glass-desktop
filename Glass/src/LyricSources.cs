// Where lyrics come from (owner-approved 2026-12-12). First the owner's own files (a folder of "Artist - Title" .lrc / .txt),
// then asked in order, stopping at the first SYNCED answer, else keeping the first plain one: LRCLIB (exact, then its search),
// KuGou, Lrcmux (relays Musixmatch and others), NetEase, Megalobiz, lyrics.ovh (plain), Genius (plain); the owner's own server
// (a URL template in Settings) first or last. Endpoints as in Wilooper/Lyrica (MIT) and the syncedlyrics library, reimplemented
// here; no borrowed cookies or tokens, no pretending to be a browser or another site (QQ Music wants its own site as the
// Referer, the Musixmatch desktop token is its app's: both left out).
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
        public static readonly string[] All = { "lrclib", "kugou", "lrcmux", "netease", "megalobiz", "lyricsovh", "genius" };

        // The order asked (Settings: up / down): lyrics_order, then any not in it in the default order; your script and your server
        // only when set. Your folder isn't in it: it always comes first
        public static List<string> OrderAll()
        {
            var ids = All.Concat(new[] { "script", "custom" }).ToList();
            var saved = Settings.Get("lyrics_order", "").Split(',').Where(ids.Contains).Distinct().ToList();
            return saved.Concat(ids.Where(i => !saved.Contains(i))).ToList();
        }
        public static IEnumerable<string> Order() { return OrderAll().Where(id => id == "script" ? LyricScript.Path().Length > 0 : id != "custom" || CustomUrl().Length > 0); }
        public static void Move(string id, int step)
        {
            List<string> o = OrderAll();
            int i = o.IndexOf(id), j = i + step;
            if (i < 0 || j < 0 || j >= o.Count) return;
            o[i] = o[j]; o[j] = id;
            Settings.Set("lyrics_order", string.Join(",", o));
        }
        public static string CustomUrl() { return Settings.Get("lyrics_custom_url", "").Trim(); }
        const string UA = "Glass desktop (lyrics in a menu bar widget)";
        const int Timeout = 4000;

        public static string Name(string id)
        {
            switch (id)
            {
                case "lrclib": return "LRCLIB"; case "kugou": return "KuGou"; case "netease": return "NetEase"; case "megalobiz": return "Megalobiz";
                case "lrcmux": return "Lrcmux"; case "lyricsovh": return "lyrics.ovh"; case "custom": return "Your server"; case "script": return "Your script"; case "folder": return "Your folder"; default: return "Genius";
            }
        }
        public static string About(string id)
        {
            switch (id)
            {
                case "lrclib": return "Synced; the exact song, then a search"; case "kugou": return "Synced (KuGou Music's lyric service)";
                case "lrcmux": return "Synced (relays Musixmatch and others)"; case "lyricsovh": return "Plain text only";
                case "genius": return "Plain text only, asked last"; default: return "Synced";
            }
        }

        // One answer: Lrc = synced LRC text, else Plain = the words without timing
        public class Hit { public string Lrc, Plain; }

        // null = this source has none for the song; throws when it couldn't be asked (offline, HTTP error, a page it can't read)
        public static Hit Ask(string id, string title, string artist, int secs, string album = null)
        {
            string q = Uri.EscapeDataString(title), a = Uri.EscapeDataString(artist);
            switch (id)
            {
                case "lrclib": // the exact song; else its search (another spelling, a " - Remastered" title), matched here
                    return Lrclib(Get("https://lrclib.net/api/get?track_name=" + q + "&artist_name=" + a + "&duration=" + secs))
                        ?? LrclibPick(Get("https://lrclib.net/api/search?track_name=" + Uri.EscapeDataString(Bare(title)) + "&artist_name=" + a), title, artist, secs);
                case "kugou":
                    {
                        string hit = KugouPick(Get("https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword=" + Uri.EscapeDataString(artist + " - " + Bare(title)) + "&duration=" + secs * 1000 + "&hash="), title, artist, secs);
                        return hit == null ? null : Kugou(Get("https://lyrics.kugou.com/download?ver=1&client=pc&" + hit + "&fmt=lrc&charset=utf8"));
                    }
                // (in the path: .NET would turn an escaped "/" back into one, AC/DC = two folders; a space instead)
                case "lyricsovh": return LyricsOvh(Get("https://api.lyrics.ovh/v1/" + Uri.EscapeDataString(artist.Replace('/', ' ')) + "/" + Uri.EscapeDataString(Bare(title).Replace('/', ' '))));
                case "script": return Own(LyricScript.Run(LyricScript.Path(), artist, title, secs, album));
                case "custom":
                    {
                        string t = CustomUrl();
                        string body = Get(Fill(t, title, artist, secs, t.Contains("{key}") ? Creds.Get("lyrics-key") : ""));
                        if (body != null && body.TrimStart().StartsWith("<")) throw new InvalidDataException("your lyrics server sent a web page"); // (a login or error page: not cached)
                        return Own(body);
                    }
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

        // Settings' Test button: the song playing through just this source (its switch and any day off ignored, nothing cached)
        public static string Test(string id, string title, string artist, int secs, string album)
        {
            var sw = System.Diagnostics.Stopwatch.StartNew();
            try
            {
                Hit h;
                if (id == "folder") h = FromFolder(title, artist);
                else h = Ask(id, title, artist, secs, album);
                string took = "  \u00B7  " + (sw.ElapsedMilliseconds / 1000.0).ToString("0.0", CultureInfo.CurrentCulture) + " s";
                return h == null ? "None for this song" + took : h.Lrc != null ? "Synced, " + Lyrics.Parse(h.Lrc).Count + " lines" + took : "Plain, " + h.Plain.Split('\n').Length + " lines" + took;
            }
            catch (Exception e) { return "Failed: " + e.Message; }
        }

        // The page, or null when the source answers 404 (= it has none)
        static string Get(string url)
        {
            try
            {
                using (var res = Http.Open(url, Timeout, UA)) using (var r = new StreamReader(res.GetResponseStream(), Encoding.UTF8))
                {
                    var sb = new StringBuilder();
                    var buf = new char[8192];
                    for (int n; (n = r.Read(buf, 0, buf.Length)) > 0; )
                        if (sb.Append(buf, 0, n).Length > (4 << 20)) throw new InvalidDataException("the answer was over 4 MB"); // (no lyrics are that big)
                    return sb.ToString();
                }
            }
            catch (WebException e)
            {
                var r = e.Response as HttpWebResponse;
                if (r != null && r.StatusCode == HttpStatusCode.NotFound) return null;
                throw;
            }
        }

        // LRCLIB /api/search: [{"trackName":"...","artistName":"...","duration":187.4,"syncedLyrics":"...","plainLyrics":"..."}]: the first
        // match with synced lyrics, else the first with plain ones
        internal static Hit LrclibPick(string json, string title, string artist, int secs)
        {
            if (json == null) return null;
            var list = new JavaScriptSerializer { MaxJsonLength = 32 << 20 }.DeserializeObject(json) as System.Collections.IList;
            if (list == null) throw new InvalidDataException("LRCLIB search changed");
            Hit plain = null;
            foreach (object r in list)
            {
                if (!Same(At(r, "trackName") + " " + At(r, "artistName"), title, artist) || !Fits(Num(At(r, "duration")), secs)) continue;
                Hit h = Found(At(r, "syncedLyrics") as string, At(r, "plainLyrics") as string);
                if (h != null && h.Lrc != null) return h;
                if (plain == null) plain = h;
            }
            return plain;
        }

        // KuGou search: {"status":200,"candidates":[{"id":"22527228","accesskey":"AA9C...","song":"...","singer":"...","duration":186000}]}
        // (duration in ms): "id=..&accesskey=.." of the first that matches, for the download
        internal static string KugouPick(string json, string title, string artist, int secs)
        {
            if (json == null) return null;
            var d = Json(json);
            if (Num(At(d, "status")) != 200) throw new InvalidDataException("KuGou status " + At(d, "status"));
            var list = At(d, "candidates") as System.Collections.ArrayList;
            if (list != null) foreach (object c in list)
                {
                    string id = At(c, "id") as string ?? Convert.ToString(At(c, "id"), CultureInfo.InvariantCulture), key = At(c, "accesskey") as string;
                    if (string.IsNullOrEmpty(id) || string.IsNullOrEmpty(key)) continue;
                    if (Same(At(c, "song") + " " + At(c, "singer"), title, artist) && Fits(Num(At(c, "duration")) / 1000, secs))
                        return "id=" + Uri.EscapeDataString(id) + "&accesskey=" + Uri.EscapeDataString(key);
                }
            return null;
        }
        // KuGou download: {"status":200,"content":"<base64 of the LRC>"}
        internal static Hit Kugou(string json)
        {
            if (json == null) return null;
            var d = Json(json);
            string b64 = At(d, "content") as string;
            if (Num(At(d, "status")) != 200 || string.IsNullOrEmpty(b64)) return null;
            string lrc = Encoding.UTF8.GetString(Convert.FromBase64String(b64));
            return Found(lrc, Regex.Replace(lrc, @"\[[^\]]*\]", ""));
        }

        // lyrics.ovh: {"lyrics":"..."} (some start with a French "Paroles de la chanson ... par ..." line)
        internal static Hit LyricsOvh(string json)
        {
            if (json == null) return null;
            string text = At(Json(json), "lyrics") as string ?? "";
            text = Regex.Replace(text.Replace("\r", ""), @"^Paroles de la chanson[^\n]*\n", "");
            return Found(null, text);
        }

        // The owner's server: the address with {artist}, {title}, {duration} (seconds) and {key} filled in; nothing else is sent
        internal static string Fill(string template, string title, string artist, int secs, string key)
        {
            string problem = UrlProblem(template);
            if (problem != null) throw new InvalidDataException(problem);
            return template.Replace("{artist}", Uri.EscapeDataString(artist)).Replace("{title}", Uri.EscapeDataString(title))
                .Replace("{duration}", secs.ToString(CultureInfo.InvariantCulture)).Replace("{key}", Uri.EscapeDataString(key ?? ""));
        }
        // Why an address for your server is refused (null = fine). The song goes only after the "?": in the path .NET turns an escaped
        // "/" back into one and folds "..", so "AC/DC" or "../admin" would reach another page
        public static string UrlProblem(string template)
        {
            if (!Regex.IsMatch(template ?? "", @"^https?://[^\s]+$", RegexOptions.IgnoreCase)) return "your lyrics server isn't a web address (http:// or https://)";
            int q = template.IndexOf('?');
            foreach (string p in new[] { "{artist}", "{title}", "{duration}", "{key}" })
            {
                int at = template.IndexOf(p, StringComparison.Ordinal);
                if (at >= 0 && (q < 0 || at < q)) return "put {artist}, {title}, {duration} and {key} after the \"?\" in your lyrics server's address";
            }
            return null;
        }

        // Its answer: LRC or plain text, or LRCLIB-style JSON ({"syncedLyrics", "plainLyrics"} or a list of those; "lyrics" also read)
        internal static Hit Own(string body)
        {
            if (body == null) return null;
            string b = body.Trim();
            if (b.StartsWith("{") || b.StartsWith("[{"))
            {
                object o = new JavaScriptSerializer { MaxJsonLength = 32 << 20 }.DeserializeObject(b);
                var list = o as System.Collections.IList;
                if (list != null) o = list.Count > 0 ? list[0] : null;
                return Found(At(o, "syncedLyrics") as string, At(o, "plainLyrics") as string ?? At(o, "lyrics") as string);
            }
            return Found(b, b);
        }

        // The owner's own lyrics: a folder of "Artist - Title" .lrc / .txt files (Settings; Music\Lyrics unless changed), checked first
        public static string Folder()
        {
            string f = Settings.Get("lyrics_folder", "").Trim();
            return f.Length > 0 ? f : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyMusic), "Lyrics");
        }
        // Its file for the song (synced LRC, or plain words), or null. The closest name wins (fewest extra words), an .lrc over a .txt
        public static Hit FromFolder(string title, string artist) { return FromFolder(Folder(), title, artist); }
        internal static Hit FromFolder(string dir, string title, string artist)
        {
            if (!Directory.Exists(dir)) return null;
            string best = null;
            int bestExtra = int.MaxValue, want = Words(Bare(title)).Length + Words(artist).Length;
            foreach (string f in Directory.EnumerateFiles(dir))
            {
                string ext = Path.GetExtension(f).ToLowerInvariant(), name = Path.GetFileNameWithoutExtension(f);
                if ((ext != ".lrc" && ext != ".txt") || !Same(name, title, artist, true)) continue;
                int extra = Math.Abs(Words(name).Length - want) * 2 + (ext == ".lrc" ? 0 : 1);
                if (extra < bestExtra) { best = f; bestExtra = extra; }
            }
            if (best == null) return null;
            string text = File.ReadAllText(best);
            return Found(text, text);
        }
        // Saves lyrics the owner added for the song as "Artist - Title.lrc" (or .txt when they have no timing); the path
        public static string Save(string title, string artist, string text) { return Save(Folder(), title, artist, text); }
        internal static string Save(string dir, string title, string artist, string text)
        {
            Directory.CreateDirectory(dir);
            string name = Regex.Replace((string.IsNullOrEmpty(artist) ? "" : artist + " - ") + Bare(title), @"[\\/:*?""<>|\x00-\x1f]", "_").Trim().TrimEnd('.');
            if (name.Length > 120) name = name.Substring(0, 120);
            bool timed = Lyrics.Parse(text) != null;
            string file = Path.Combine(dir, name + (timed ? ".lrc" : ".txt")), other = Path.Combine(dir, name + (timed ? ".txt" : ".lrc"));
            File.WriteAllText(file, text.Replace("\r\n", "\n").Trim() + "\n");
            if (File.Exists(other)) File.Delete(other); // (the new one replaces it)
            return file;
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
            string t = Regex.Replace(title ?? "", @"\s*[\(\[](?i:feat\.?|ft\.?|featuring)\s[^\)\]]*[\)\]]", "");
            // "(with Swae Lee)": a lowercase "with" and only capitalised names after it ("(With Me)" is part of the title)
            t = Regex.Replace(t, @"\s*[\(\[]with\s+\p{Lu}[^\s\)\]]*(\s+(&|and|x|,)?\s*\p{Lu}[^\s\)\]]*)*[\)\]]", "").Trim(); // (" (feat. The Weeknd)": the sites list the song without it)
            return Regex.Replace(t, @"\s[-\u2013\u2014]\s[^-\u2013\u2014]*\b(remaster(ed)?|live|edit|remix|mix|version|mono|stereo|acoustic|\d{4})\b[^-\u2013\u2014]*$", "", RegexOptions.IgnoreCase);
        }

        // Every word of the title, and one of the artist's (when it has any), is in what the site shows. Your folder (all): every word
        // of the first artist named but "the" / "a" / "an" (The Lumineers isn't "The Beatles - Here Comes the Sun.lrc")
        static bool Same(string shown, string title, string artist, bool all = false)
        {
            var have = new HashSet<string>(Words(shown));
            string[] t = Words(Bare(title)), ar = Words(artist);
            if (all) ar = Words(Regex.Split(artist ?? "", @"\s*(?:,|&|;|\bfeat\.?|\bft\.?|\bwith\b)\s*", RegexOptions.IgnoreCase)[0]).Where(w => w != "the" && w != "a" && w != "an").ToArray();
            return t.Length > 0 && t.All(have.Contains) && (ar.Length == 0 || (all ? ar.All(have.Contains) : ar.Any(have.Contains)));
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
            var lines = plain.Trim().Replace("\r", "").Split('\n').Select(l => l.Trim()).Where(l => !Regex.IsMatch(l, @"^\[.*\]$")).ToList();
            while (lines.Count > 0 && lines[0] == "") lines.RemoveAt(0);
            double total = lines.Sum(l => l.Length + 12), t = secs * 0.06, span = secs * 0.88;
            var sb = new StringBuilder();
            sb.AppendLine("[glass:spread]"); // (the player says "not synced")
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
                || !Same("Self Control Frank Ocean", "Self Control", "Frank Ocean") || Bare("Rock - Paper") != "Rock - Paper" || Bare("Hold On (With Me)") != "Hold On (With Me)" || Bare("Sunflower (with Swae Lee)") != "Sunflower" || Bare("My Only Vice (feat. Someone)") != "My Only Vice" || !Same("Here Comes the Sun - Remastered 2009 The Beatles", "Here Comes the Sun - Remastered 2009", "The Beatles")) bad.Add("remaster / live titles");
            // LRCLIB search: a remaster title, the wrong length skipped, synced preferred
            string ls = "[{\"trackName\":\"Here Comes The Sun\",\"artistName\":\"The Beatles\",\"duration\":240.0,\"syncedLyrics\":\"[00:01.00] x\\n[00:02.00] y\"}," +
                        "{\"trackName\":\"Here Comes The Sun\",\"artistName\":\"The Beatles\",\"duration\":187.4,\"plainLyrics\":\"plain\",\"syncedLyrics\":null}," +
                        "{\"trackName\":\"Here Comes The Sun - 2019 Mix\",\"artistName\":\"The Beatles / The Beatles\",\"duration\":185.6,\"syncedLyrics\":\"[00:15.63] Here comes the sun\\n[00:19.18] and I say\"}]";
            var lh = LrclibPick(ls, "Here Comes the Sun - Remastered 2009", "The Beatles", 185);
            if (!synced(lh) || !lh.Lrc.Contains("and I say") || LrclibPick("[]", "a", "b", 1) != null) bad.Add("lrclib search");
            string ks = "{\"status\":200,\"info\":\"OK\",\"candidates\":[{\"id\":\"1\",\"accesskey\":\"K1\",\"song\":\"Other\",\"singer\":\"The Beatles\",\"duration\":186000}," +
                        "{\"id\":\"22527228\",\"accesskey\":\"AA9C\",\"song\":\"Here Comes the Sun\",\"singer\":\"The Beatles\",\"duration\":186000}]}";
            string kd = "{\"status\":200,\"fmt\":\"lrc\",\"content\":\"" + Convert.ToBase64String(Encoding.UTF8.GetBytes("[ti:Here Comes The Sun]\n[00:15.63]Here comes the sun\n[00:19.18]Here comes the sun and I say")) + "\"}";
            bool kt = false; try { KugouPick("{\"status\":500}", "a", "b", 1); } catch (InvalidDataException) { kt = true; }
            if (KugouPick(ks, "Here Comes the Sun", "The Beatles", 185) != "id=22527228&accesskey=AA9C" || KugouPick(ks, "Here Comes the Sun", "The Beatles", 200) != null || !kt || !synced(Kugou(kd))) bad.Add("kugou");
            var ov = LyricsOvh("{\"lyrics\":\"Paroles de la chanson Here Comes The Sun par The Beatles\\r\\nHere comes the sun\\nDoo-d'n doo-doo\"}");
            if (ov == null || ov.Lrc != null || ov.Plain != "Here comes the sun\nDoo-d'n doo-doo") bad.Add("lyrics.ovh");
            // the owner's server: only artist / title / length / key filled in, escaped; its answer as LRC, text or LRCLIB JSON
            string fu = Fill("http://localhost:8080/lyrics?a={artist}&t={title}&d={duration}&k={key}", "A&B?", "C/D", 185, "s e");
            bool ft = false; try { Fill("file:///c:/x?{title}", "a", "b", 1, ""); } catch (InvalidDataException) { ft = true; }
            bool fp = false; try { Fill("http://localhost:8080/lyrics/{artist}/{title}", "../../admin", "AC/DC", 1, ""); } catch (InvalidDataException) { fp = true; }
            if (fu != "http://localhost:8080/lyrics?a=C%2FD&t=A%26B%3F&d=185&k=s%20e" || !ft || !fp || UrlProblem("https://x.example/l?t={title}") != null) bad.Add("your server address");
            if (!synced(Own("[00:01.00] one\n[00:02.00] two")) || Own("just words").Plain != "just words" || !synced(Own("{\"syncedLyrics\":\"[00:01.00] a\\n[00:02.00] b\"}"))
                || Own("[{\"plainLyrics\":\"p\"}]").Plain != "p" || Own("{\"lyrics\":\"q\"}").Plain != "q" || Own(null) != null) bad.Add("your server answers");
            // the owner's folder: saved, found again by a fuzzy name, the closest file wins, the .lrc over the .txt
            string dir = Path.Combine(Path.GetTempPath(), "glass-lyrics-folder-" + Guid.NewGuid().ToString("N"));
            try
            {
                string f1 = Save(dir, "Here Comes the Sun - Remastered 2009", "The Beatles", "Here comes the sun\r\nAnd I say");
                File.WriteAllText(Path.Combine(dir, "The Beatles - Here Comes the Sun (Live in Tokyo).lrc"), "[00:01.00] live\n[00:02.00] live");
                Hit got = FromFolder(dir, "Here Comes the Sun", "The Beatles");
                bool okf = Path.GetFileName(f1) == "The Beatles - Here Comes the Sun.txt" && got != null && got.Lrc == null && got.Plain.Contains("And I say");
                string f2 = Save(dir, "Here Comes the Sun", "The Beatles", "[00:15.63] Here comes the sun\n[00:19.18] And I say");
                got = FromFolder(dir, "Here Comes the Sun", "The Beatles");
                okf &= f2.EndsWith(".lrc") && !File.Exists(f1) && got != null && got.Lrc != null && got.Lrc.StartsWith("[00:15.63]") && FromFolder(dir, "Something", "The Beatles") == null
                    && Path.GetFileName(Save(dir, "a/b:c?", "AC|DC", "x")) == "AC_DC - a_b_c_.txt"
                    && FromFolder(dir, "Here Comes the Sun", "The Lumineers") == null && FromFolder(dir, "Here Comes the Sun", "Beatles, Billy Preston") != null;
                if (!okf) bad.Add("your folder");
            }
            finally { try { Directory.Delete(dir, true); } catch { } }
            // your folder's .lrc with <mm:ss.xx> word stamps: the line, and how far the word light is, at a few moments (and after a seek)
            string dir2 = Path.Combine(Path.GetTempPath(), "glass-lyrics-words-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(dir2);
                File.WriteAllText(Path.Combine(dir2, "The Beatles - Here Comes the Sun.lrc"),
                    "[ar:The Beatles]\n[00:15.00]<00:15.00>Here <00:15.50>comes <00:16.00>the <00:16.50>sun<00:17.00>\n[00:19.00]<00:19.00>And <00:19.40>I <00:19.80>say\n");
                Hit wh = FromFolder(dir2, "Here Comes the Sun", "The Beatles");
                List<Lyrics.Line> w = wh == null ? null : Lyrics.Parse(wh.Lrc);
                Func<double, int> wl = secs => Lyrics.At(w, TimeSpan.FromSeconds(secs));
                Func<double, double> wf = secs => Lyrics.Frac(w[0], TimeSpan.FromSeconds(secs), TimeSpan.FromSeconds(19));
                if (w == null || w.Count != 2 || w[0].Text != "Here comes the sun" || wl(14) != -1 || wl(15.2) != 0 || wl(19.5) != 1 || wl(15.1) != 0
                    || Math.Abs(wf(15.75) - 8 / 18.0) > 0.01 || Math.Abs(wf(16.6) - 15.6 / 18) > 0.01 || wf(18) != 1) bad.Add("your folder: word stamps");
            }
            finally { try { Directory.Delete(dir2, true); } catch { } }
            // plain text from your server: spread over the song, marked not synced, the right line at a few moments (and after a seek)
            Hit pu = Own("one\ntwo\nthree\nfour");
            List<Lyrics.Line> pl = pu == null || pu.Plain == null ? null : Lyrics.Parse(Spread(pu.Plain, 100));
            Func<double, int> pa = secs => Lyrics.At(pl, TimeSpan.FromSeconds(secs));
            if (pl == null || pl.Count != 4 || !pl.All(x => x.Guessed) || pa(5) != -1 || pa(7) != 0 || pa(30) != 1 || pa(94) != 3 || pa(50) != 2) bad.Add("your server: plain timing");
            return (bad.Count == 0 ? "PASS" : "FAIL") + " lyric sources (saved samples: LRCLIB get + search, KuGou, Lrcmux, NetEase, Megalobiz, lyrics.ovh, Genius, your server, your folder; matching, plain spread)" + (bad.Count == 0 ? "" : ": " + string.Join(", ", bad));
        }

        // Live, on request (GLASS_PERF_LYRICS=1 Glass.exe --perf <dir>): asks every source (switches and day-offs ignored, nothing cached)
        // for a few songs that are hard to find (remaster titles, Japanese, Spanish, Hindi, indie) and writes which answer from this PC
        // to <dir>\lyric-probe.txt; songs are only numbered there, never named
        public static void Probe(string dir)
        {
            var report = new StringBuilder();
            var songs = new[] {
                new { T = "Here Comes the Sun - Remastered 2009", A = "The Beatles", S = 185 }, new { T = "Bohemian Rhapsody - Remastered 2011", A = "Queen", S = 354 },
                new { T = "Lemon", A = "\u7C73\u6D25\u7384\u5E2B", S = 255 }, new { T = "Despacito", A = "Luis Fonsi", S = 229 },
                new { T = "Tum Hi Ho", A = "Arijit Singh", S = 262 }, new { T = "Motion Sickness", A = "Phoebe Bridgers", S = 230 } };
            var order = All.Concat(CustomUrl().Length > 0 ? new[] { "custom" } : new string[0]).ToArray();
            for (int n = 0; n < songs.Length; n++)
            {
                var song = songs[n];
                string first = null, plain = null;
                foreach (string id in order)
                {
                    var sw = System.Diagnostics.Stopwatch.StartNew();
                    string got;
                    try
                    {
                        Hit h = Ask(id, song.T, song.A, song.S);
                        got = h == null ? "none for this song" : h.Lrc != null ? "SYNCED, " + Lyrics.Parse(h.Lrc).Count + " lines" : "plain, " + h.Plain.Split('\n').Length + " lines";
                        if (h != null && h.Lrc != null && first == null) first = Name(id);
                        if (h != null && h.Lrc == null && plain == null) plain = Name(id);
                    }
                    catch (Exception e) { got = "FAILED: " + e.Message; }
                    report.AppendLine(string.Format("song {0}  {1,-12} {2,6} ms  {3}", n + 1, Name(id), sw.ElapsedMilliseconds, got));
                }
                report.AppendLine(string.Format("song {0}  => {1}", n + 1, first != null ? "synced from " + first : plain != null ? "plain from " + plain : "NONE"));
            }
            Directory.CreateDirectory(dir);
            File.WriteAllText(Path.Combine(dir, "lyric-probe.txt"), report.ToString());
        }
    }
}
