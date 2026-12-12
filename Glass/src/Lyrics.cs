// Lyrics for the song playing: LRCLIB first, then the backup sources in LyricSources.cs (first synced answer wins, else the
// first plain one, spread over the song). Only the title, artist and song length are sent, once per song (also while paused, so
// the card has them when opened). Answers are kept on disk (%LOCALAPPDATA%\Glass\lyrics, file names hashed), "none" too for 7 days,
// so a song is looked up once. Line(t) gives the line being sung at song time t.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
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

        public static void Start() { Media.Changed += Check; ThreadPool.QueueUserWorkItem(_ => Trim()); }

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
                List<Line> lines = Parse(Stored(key, title, artist, secs, out sure));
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

        static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Glass\lyrics");
        static string File(string key)
        {
            ulong h = 14695981039346656037;
            foreach (char c in key) { h ^= c; h *= 1099511628211; }
            return Path.Combine(Dir, h.ToString("x16") + ".lrc");
        }

        // A cache file ends with this line, so one cut short (Glass killed mid-write) is never trusted. Just the line = "none"
        const string End = "[glass:end]";

        // What the cache has for the song: true = an answer (lrc, or null for "none" less than 7 days old); false = ask the sources
        internal static bool Cached(string file, out string lrc)
        {
            lrc = null;
            try
            {
                var f = new FileInfo(file);
                if (!f.Exists) return false;
                string s = System.IO.File.ReadAllText(file).TrimEnd();
                if (!s.EndsWith(End, StringComparison.Ordinal)) return false; // (cut short)
                s = s.Substring(0, s.Length - End.Length);
                if (s.Trim().Length == 0) return DateTime.UtcNow - f.LastWriteTimeUtc < TimeSpan.FromDays(7);
                lrc = s;
                return true;
            }
            catch { return false; }
        }

        // Written whole or not at all: a .tmp next to it, then moved over the old one
        internal static void Keep(string file, string lrc)
        {
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(file));
                System.IO.File.WriteAllText(file + ".tmp", (lrc ?? "").TrimEnd() + "\n" + End + "\n");
                if (System.IO.File.Exists(file)) System.IO.File.Delete(file);
                System.IO.File.Move(file + ".tmp", file);
            }
            catch { }
        }

        // Once at start (a pool thread): the cache keeps the 2500 newest songs once it passes 3000
        static void Trim()
        {
            try
            {
                if (!Directory.Exists(Dir)) return;
                var files = new DirectoryInfo(Dir).GetFiles("*.lrc");
                if (files.Length > 3000) foreach (var f in files.OrderByDescending(f => f.LastWriteTimeUtc).Skip(2500)) f.Delete();
                foreach (var t in new DirectoryInfo(Dir).GetFiles("*.tmp")) t.Delete(); // (left by a kill mid-write)
            }
            catch { }
        }

        // The song's LRC text (null = none), from the disk cache, else from the sources. sure = a real answer (kept for the session);
        // false when a source failed (offline, timed out, an error): asked again when the song comes back
        static string Stored(string key, string title, string artist, int secs, out bool sure)
        {
            string file = File(key), lrc;
            if (Cached(file, out lrc)) { sure = true; return lrc; }
            bool disk;
            lrc = Fetch(title, artist, secs, out sure, out disk);
            if (disk) Keep(file, lrc);
            return lrc;
        }

        // Asks each source in turn (its Settings switch on, not on a day off) until one has synced lyrics; else the first plain answer.
        // disk = keep it on disk: synced; "none" when every source asked answered; plain only when none failed or was on a day off
        // (one of those may have it synced). A source that errors gets a day off, only if another one answered this time (else the PC
        // or its network is the problem); a timeout or a TLS failure (slow Wi-Fi, a captive portal) never gives one
        static string Fetch(string title, string artist, int secs, out bool sure, out bool disk)
        {
            bool failed = false, skipped = false, answered = false;
            var benched = new List<string>();
            string plain = null, found = null;
            foreach (string id in LyricSources.All)
            {
                if (!Settings.On("lyrics_src_" + id, true)) continue;
                if (Settings.Num("lyrics_off_" + id, 0) > DateTime.UtcNow.ToOADate()) { skipped = true; continue; } // (failing lately: a day off)
                LyricSources.Hit h;
                try { h = LyricSources.Ask(id, title, artist, secs); answered = true; }
                catch (Exception e)
                {
                    failed = true;
                    var we = e as WebException;
                    var st = we != null ? we.Status : WebExceptionStatus.Success;
                    if (st == WebExceptionStatus.NameResolutionFailure || st == WebExceptionStatus.ConnectFailure || st == WebExceptionStatus.Timeout
                        || st == WebExceptionStatus.TrustFailure || st == WebExceptionStatus.SecureChannelFailure) continue;
                    Log.Write(LyricSources.Name(id) + " lyrics failed: " + e.GetType().Name + " " + (we != null ? st.ToString() : "")); // (never the song)
                    benched.Add(id);
                    continue;
                }
                if (h == null) continue;
                if (h.Lrc != null) { found = h.Lrc; break; }
                if (plain == null) plain = LyricSources.Spread(h.Plain, secs);
            }
            if (answered && benched.Count > 0)
            {
                string until = DateTime.UtcNow.AddDays(1).ToOADate().ToString(CultureInfo.InvariantCulture);
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { foreach (string id in benched) Settings.Set("lyrics_off_" + id, until); }));
            }
            if (found != null) { sure = disk = true; return found; } // (synced: the best there is, whatever else failed)
            sure = plain != null || !failed;
            disk = plain != null ? !failed && !skipped : !failed;
            return plain;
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
            string k = "a|b|1";
            ok &= File(k) == File(k) && File(k) != File("a|b|2") && File(k).EndsWith(".lrc") && !File(k).Contains("a|b");
            // the cache: written whole, read back; one cut short (a kill mid-write) is asked again; "none" kept
            string tmp = Path.Combine(Path.GetTempPath(), "glass-lyrics-check-" + Guid.NewGuid().ToString("N") + ".lrc"), got;
            try
            {
                Keep(tmp, "[00:01.00] one\n[00:02.00] two");
                ok &= Cached(tmp, out got) && Parse(got).Count == 2 && !System.IO.File.Exists(tmp + ".tmp");
                string whole = System.IO.File.ReadAllText(tmp);
                System.IO.File.WriteAllText(tmp, whole.Substring(0, whole.IndexOf("two")));
                ok &= !Cached(tmp, out got);
                Keep(tmp, null);
                ok &= Cached(tmp, out got) && got == null;
                System.IO.File.WriteAllText(tmp, "");
                ok &= !Cached(tmp, out got);
            }
            finally { try { System.IO.File.Delete(tmp); } catch { } }
            return (ok ? "PASS" : "FAIL") + " lyrics parse check (and the cache: hashed names, whole writes, a cut-short file asked again)";
        }
    }
}
