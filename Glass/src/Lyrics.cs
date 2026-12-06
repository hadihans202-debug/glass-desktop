// Synced lyrics for the song playing, from lrclib.net (free, no account). Only the title, artist and song length
// are sent, once per song (also while paused, so the card has them when opened); answers (or "none") are kept for the session, so a song
// is never looked up twice. Line(t) gives the line being sung at song time t.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

namespace Glass
{
    public static class Lyrics
    {
        public class Line { public TimeSpan At; public string Text; }
        static readonly Dictionary<string, List<Line>> cache = new Dictionary<string, List<Line>>(); // null = none found
        static string asked;
        public static List<Line> Current; // for the song playing; null = none (yet)
        public static TimeSpan Offset; // this song's timing fix (right-click the lyrics): + shows lines sooner
        public static event Action Changed;

        public static void Start() { Media.Changed += Check; }

        public static void Check()
        {
            if (!Media.Has || !Settings.On("lyrics", true)) { Set(null); return; } // (switched off in Settings: none fetched or shown)
            Offset = TimeSpan.FromSeconds(Settings.Num(OffsetKey(), 0));
            string key = Media.Title + "|" + Media.Artist + "|" + (int)Media.Duration.TotalSeconds;
            List<Line> got;
            if (cache.TryGetValue(key, out got)) { Set(got); return; }
            Set(null);
            if (key == asked || Media.Duration <= TimeSpan.Zero) return;
            asked = key;
            string title = Media.Title, artist = Media.Artist ?? "";
            int secs = (int)Math.Round(Media.Duration.TotalSeconds);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                bool sure;
                List<Line> lines = Fetch(title, artist, secs, out sure);
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!sure) { asked = null; return; } // offline or timed out: asked again next time this song plays/changes
                    if (cache.Count > 200) cache.Clear();
                    cache[key] = lines;
                    if (key == Media.Title + "|" + Media.Artist + "|" + (int)Media.Duration.TotalSeconds && Settings.On("lyrics", true)) Set(lines); // (switched off meanwhile: not shown)
                }));
            });
        }

        // Nudges this song's lyrics (seconds; 0 = back to as published). Kept per song in Glass's settings
        public static void Nudge(double seconds)
        {
            if (!Media.Has) return;
            Offset = seconds == 0 ? TimeSpan.Zero : Offset + TimeSpan.FromSeconds(seconds);
            Settings.Set(OffsetKey(), Offset.TotalSeconds);
        }

        // A short stable name for the song (titles can hold characters the settings file can't)
        static string OffsetKey()
        {
            uint h = 2166136261;
            foreach (char c in Media.Title + "|" + Media.Artist) { h ^= c; h *= 16777619; }
            return "lyrics_offset_" + h.ToString("x8");
        }

        static void Set(List<Line> lines) { if (lines == Current) return; Current = lines; if (Changed != null) Changed(); }

        // sure = the answer is real (lyrics, or lrclib says it has none); false when offline / timed out
        static List<Line> Fetch(string title, string artist, int secs, out bool sure)
        {
            sure = false;
            try
            {
                ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; // TLS 1.2
                using (var wc = new WebClient { Encoding = Encoding.UTF8 })
                {
                    wc.Headers[HttpRequestHeader.UserAgent] = "Glass desktop (lyrics in a menu bar widget)";
                    string json = wc.DownloadString("https://lrclib.net/api/get?track_name=" + Uri.EscapeDataString(title) +
                        "&artist_name=" + Uri.EscapeDataString(artist) + "&duration=" + secs);
                    var d = new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
                    object synced;
                    sure = true;
                    return d.TryGetValue("syncedLyrics", out synced) && synced is string ? Parse((string)synced) : null;
                }
            }
            catch (WebException e)
            {
                var r = e.Response as HttpWebResponse;
                sure = r != null && r.StatusCode == HttpStatusCode.NotFound; // lrclib has none for this song
                return null;
            }
            catch { return null; }
        }

        // "[01:02.34] words" lines; empty lines (instrumental gaps) kept so the old line doesn't linger
        public static List<Line> Parse(string lrc)
        {
            var lines = new List<Line>();
            foreach (Match m in Regex.Matches(lrc ?? "", @"^\[(\d+):(\d+(?:\.\d+)?)\](.*)$", RegexOptions.Multiline))
                lines.Add(new Line
                {
                    At = TimeSpan.FromMinutes(int.Parse(m.Groups[1].Value)) + TimeSpan.FromSeconds(double.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture)),
                    Text = m.Groups[3].Value.Trim()
                });
            lines.Sort((a, b) => a.At.CompareTo(b.At));
            return lines.Count > 0 ? lines : null;
        }

        // The index of the line being sung at t, or -1 before the first
        public static int At(List<Line> lines, TimeSpan t)
        {
            int i = -1;
            if (lines != null) while (i + 1 < lines.Count && lines[i + 1].At <= t) i++;
            return i;
        }

        public static string SelfCheck()
        {
            List<Line> l = Parse("[00:01.50] one\r\n[00:04.00] two\r\n[00:07.25]\r\n[01:00.00] four");
            bool ok = l != null && l.Count == 4 && At(l, TimeSpan.FromSeconds(1)) == -1 && At(l, TimeSpan.FromSeconds(5)) == 1 && l[2].Text == "" && At(l, TimeSpan.FromSeconds(61)) == 3;
            return (ok ? "PASS" : "FAIL") + " lyrics parse check";
        }
    }
}
