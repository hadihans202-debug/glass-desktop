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
        // A line from its first stamp; Guessed = plain words spread over the song (not synced); WordAt / WordChar = its <mm:ss.xx> word
        // stamps (seconds) and where each word starts in Text, or null
        public class Line { public TimeSpan At; public string Text; public bool Guessed; public double[] WordAt; public int[] WordChar; }
        static readonly Dictionary<string, List<Line>> cache = new Dictionary<string, List<Line>>(); // null = none found
        static string asked;
        public static List<Line> Current; // for the song playing; null = none (yet)
        public static bool Missing; // looked up, and no source (nor your folder) has lyrics for the song playing
        public static TimeSpan Offset; // this song's timing fix (right-click the lyrics): + shows lines sooner
        public static event Action Changed;

        public static void Start() { Media.Changed += Check; ThreadPool.QueueUserWorkItem(_ => Trim()); }

        public static void Check()
        {
            if (!Media.Has || !Settings.On("lyrics", true)) { Set(null); return; } // (switched off in Settings: none fetched or shown)
            Offset = TimeSpan.FromSeconds(Settings.Num(OffsetKey(), 0));
            string key = Media.Title + "|" + Media.Artist + "|" + (int)Media.Duration.TotalSeconds;
            List<Line> got;
            if (cache.TryGetValue(key, out got)) { Set(got, got == null); return; }
            Set(null);
            if (key == asked) return; // (no length yet: only your folder is read, below)
            asked = key;
            string title = Media.Title, artist = Media.Artist ?? "", album = Media.Album;
            int secs = (int)Math.Round(Media.Duration.TotalSeconds);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                bool sure;
                List<Line> lines = Parse(Stored(key, title, artist, secs, album, out sure));
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!sure) { asked = null; return; } // offline or timed out: asked again next time this song plays/changes
                    if (cache.Count > 200) cache.Clear();
                    cache[key] = lines;
                    if (key == Media.Title + "|" + Media.Artist + "|" + (int)Media.Duration.TotalSeconds && Settings.On("lyrics", true)) Set(lines, lines == null); // (switched off meanwhile: not shown)
                }));
            });
        }

        // Nudges this song's lyrics (seconds; 0 = back to as published). Kept per song in Glass's settings
        public static void Nudge(double seconds)
        {
            if (!Media.Has) return;
            Offset = seconds == 0 ? TimeSpan.Zero : Offset + TimeSpan.FromSeconds(seconds);
            if (Offset == TimeSpan.Zero) Settings.Clear(OffsetKey()); // (as published: no key left behind)
            else Settings.Set(OffsetKey(), Offset.TotalSeconds);
        }

        // A short stable name for the song (titles can hold characters the settings file can't)
        static string OffsetKey()
        {
            uint h = 2166136261;
            foreach (char c in Media.Title + "|" + Media.Artist) { h ^= c; h *= 16777619; }
            return "lyrics_offset_" + h.ToString("x8");
        }

        static void Set(List<Line> lines, bool missing = false) { if (lines == Current && missing == Missing) return; Current = lines; Missing = missing; if (Changed != null) Changed(); }

        // Asked again for the song playing (lyrics were just added to your folder)
        public static void Again()
        {
            if (!Media.Has) return;
            cache.Remove(Media.Title + "|" + Media.Artist + "|" + (int)Media.Duration.TotalSeconds);
            asked = null;
            Check();
        }

        // Your script, server, key or the sources' order changed: every cached answer ("none" and plain ones too) is dropped
        public static void Forget()
        {
            cache.Clear();
            asked = null;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try { if (Directory.Exists(Dir)) foreach (string f in Directory.GetFiles(Dir, "*.lrc")) System.IO.File.Delete(f); } catch { }
                App.Wpf.Dispatcher.BeginInvoke(new Action(Check));
            });
        }

        static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Glass\lyrics");
        static string File(string key)
        {
            ulong h = 14695981039346656037;
            foreach (char c in "2|" + key) { h ^= c; h *= 1099511628211; } // (2: the lookups got better, "(feat. ...)" dropped: older "none" answers are asked again)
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
        static string Stored(string key, string title, string artist, int secs, string album, out bool sure)
        {
            string file = File(key), lrc;
            LyricSources.Hit own = null;
            try { own = LyricSources.FromFolder(title, artist); } catch { } // (your own files first; never cached: the folder is the cache)
            if (own != null && own.Lrc != null) { sure = true; return own.Lrc; }
            if (secs <= 0) { sure = true; return null; } // (the app gives no length: the sources need it; asked when it does, a new key)
            // your plain words: the sources are still asked, for synced timing to put them on
            if (own == null && Cached(file, out lrc)) { sure = true; return lrc; }
            bool disk;
            lrc = Fetch(title, artist, secs, album, own != null ? own.Plain : null, out sure, out disk);
            if (disk && own == null) Keep(file, lrc);
            return lrc;
        }

        // Asks each source in turn (its Settings switch on, not on a day off) until one has synced lyrics; else the first plain answer
        // (spread over the song, marked not synced). Plain words found before a synced answer (yours, or a source ranked above it)
        // are put on its timing when the sung lines match one to one.
        // disk = keep it on disk: synced; "none" when every source asked answered; plain only when none failed or was on a day off
        // (one of those may have it synced). A source that errors gets a day off, only if another one answered this time (else the PC
        // or its network is the problem); a timeout or a TLS failure (slow Wi-Fi, a captive portal) never gives one
        static string Fetch(string title, string artist, int secs, string album, string plainFirst, out bool sure, out bool disk)
        {
            bool failed = false, skipped = false, answered = false;
            var benched = new List<string>();
            string plain = plainFirst, found = null;
            foreach (string id in LyricSources.Order())
            {
                if (!Settings.On("lyrics_src_" + id, true)) continue;
                if (Settings.Num("lyrics_off_" + id, 0) > DateTime.UtcNow.ToOADate()) { skipped = true; continue; } // (failing lately: a day off)
                LyricSources.Hit h;
                try { h = LyricSources.Ask(id, title, artist, secs, album); answered = true; }
                catch (Exception e)
                {
                    failed = true;
                    if (e is TimeoutException || e is LyricScript.NotNow) continue; // (your script ran too long, or Explorer was restarting: asked again next time, no day off)
                    var we = e as WebException;
                    var st = we != null ? we.Status : WebExceptionStatus.Success;
                    if (st == WebExceptionStatus.NameResolutionFailure || st == WebExceptionStatus.ConnectFailure || st == WebExceptionStatus.Timeout
                        || st == WebExceptionStatus.TrustFailure || st == WebExceptionStatus.SecureChannelFailure) continue;
                    Log.Write(LyricSources.Name(id) + " lyrics failed: " + e.GetType().Name + " " + (we != null ? st.ToString() : "")); // (never the song)
                    benched.Add(id);
                    continue;
                }
                if (h == null) continue;
                if (h.Lrc != null) { found = plain != null ? Retime(plain, h.Lrc) ?? h.Lrc : h.Lrc; break; }
                if (plain == null) plain = h.Plain;
            }
            if (answered && benched.Count > 0)
            {
                string until = DateTime.UtcNow.AddDays(1).ToOADate().ToString(CultureInfo.InvariantCulture);
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { foreach (string id in benched) Settings.Set("lyrics_off_" + id, until); }));
            }
            if (found != null) { sure = disk = true; return found; } // (synced: the best there is, whatever else failed)
            sure = plain != null || !failed;
            disk = plain != null ? !failed && !skipped : !failed;
            return plain == null ? null : LyricSources.Spread(plain, secs);
        }

        // "[01:02.34] words" lines; empty lines (instrumental gaps) kept so the old line doesn't linger
        public static List<Line> Parse(string lrc)
        {
            if (string.IsNullOrEmpty(lrc)) return null;
            // [offset:+500] (ms): + shows the lines sooner, as players read it
            Match om = Regex.Match(lrc, @"^\s*\[offset:\s*([+-]?\d+)\s*\]", RegexOptions.Multiline | RegexOptions.IgnoreCase);
            double offset = om.Success ? int.Parse(om.Groups[1].Value, CultureInfo.InvariantCulture) / 1000.0 : 0;
            bool guessed = Regex.IsMatch(lrc, @"^\[glass:spread\]", RegexOptions.Multiline); // (plain words spread over the song: not synced)
            var lines = new List<Line>();
            foreach (string raw in lrc.Replace("\r", "").Split('\n'))
            {
                // one or more stamps ([01:02.34][01:40.00] a chorus sung twice), then the words; <01:02.80> word stamps inside them
                Match m = Regex.Match(raw, @"^\s*((?:\[\d+:\d+(?:[.:]\d+)?\]\s*)+)(.*)$");
                if (!m.Success) continue;
                string text = m.Groups[2].Value;
                List<double> wordAt = null; List<int> wordChar = null;
                if (text.IndexOf('<') >= 0)
                {
                    var sb = new StringBuilder();
                    int last = 0;
                    foreach (Match w in Regex.Matches(text, @"<(\d+):(\d+)(?:[.:](\d+))?>"))
                    {
                        if (wordAt == null) { wordAt = new List<double>(); wordChar = new List<int>(); }
                        sb.Append(text, last, w.Index - last);
                        wordAt.Add(Secs(w) - offset); wordChar.Add(sb.Length);
                        last = w.Index + w.Length;
                    }
                    if (wordAt != null) text = sb.Append(text.Substring(last)).ToString();
                }
                int lead = text.Length - text.TrimStart().Length;
                text = text.Trim();
                foreach (Match st in Regex.Matches(m.Groups[1].Value, @"\[(\d+):(\d+)(?:[.:](\d+))?\]"))
                    lines.Add(new Line
                    {
                        At = TimeSpan.FromSeconds(Math.Max(0, Secs(st) - offset)), Text = text, Guessed = guessed,
                        WordAt = wordAt == null ? null : wordAt.ToArray(), WordChar = wordChar == null ? null : wordChar.Select(c => Math.Max(0, Math.Min(text.Length, c - lead))).ToArray()
                    });
            }
            lines = lines.OrderBy(l => l.At).ToList(); // (stable: lines stamped at the same moment keep their order)
            return lines.Count > 0 ? lines : null;
        }
        // mm, ss and the fraction (2 or 3 digits, after "." or ":") of a stamp
        static double Secs(Match m)
        {
            double s = int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture) * 60 + int.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture);
            return m.Groups[3].Success ? s + double.Parse("0." + m.Groups[3].Value, CultureInfo.InvariantCulture) : s;
        }

        // How far through line l the singing is at t (0..1 of its characters), for the word-by-word light: from its word stamps
        // when it has them, else estimated from the line's length and the next line's start (end)
        public static double Frac(Line l, TimeSpan t, TimeSpan end)
        {
            if (l.WordAt == null || l.Text.Length == 0)
                return (t - l.At).TotalSeconds / Math.Max(0.3, Math.Min((end - l.At).TotalSeconds, 0.9 + 0.075 * l.Text.Length));
            double now = t.TotalSeconds;
            int k = -1;
            while (k + 1 < l.WordAt.Length && l.WordAt[k + 1] <= now) k++;
            if (k < 0) return l.WordChar[0] / (double)l.Text.Length;
            int from = l.WordChar[k], to = k + 1 < l.WordChar.Length ? l.WordChar[k + 1] : l.Text.Length;
            double wEnd = k + 1 < l.WordAt.Length ? l.WordAt[k + 1] : Math.Min(end.TotalSeconds, l.WordAt[k] + 1);
            double p = wEnd > l.WordAt[k] ? Math.Min(1, (now - l.WordAt[k]) / (wEnd - l.WordAt[k])) : 1;
            return (from + (to - from) * p) / l.Text.Length;
        }

        // The higher-ranked source's plain words on a lower one's synced timing, when they have the same number of sung lines
        // (your words, their timing); null when they don't match (the synced lyrics are then used as they are)
        internal static string Retime(string plain, string lrc)
        {
            var words = plain.Replace("\r", "").Split('\n').Select(x => x.Trim()).Where(x => x.Length > 0 && !Regex.IsMatch(x, @"^\[.*\]$")).ToList();
            List<Line> timed = Parse(lrc);
            if (timed == null || words.Count == 0 || timed.Count(x => x.Text.Length > 0) != words.Count) return null;
            var sb = new StringBuilder();
            int k = 0;
            foreach (Line x in timed) sb.AppendLine(LyricSources.Stamp(x.At) + (x.Text.Length > 0 ? words[k++] : ""));
            return sb.ToString();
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
            // every stamp form ([mm:ss] [mm:ss.xxx] [mm:ss:xx] [mm:ss.x], two on one line) and [offset:] (-500: half a second later);
            // the line at a few moments, also after seeking back
            Func<List<Line>, double, int> line = (ls, secs) => At(ls, TimeSpan.FromSeconds(secs));
            Func<Line, double, bool> at = (x, secs) => Math.Abs(x.At.TotalSeconds - secs) < 0.01;
            List<Line> f = Parse("[ti:x]\n[offset:-500]\n[00:01]one\n[00:04.250][00:20.00] two\n[00:07:50]three\n[00:10.5]four");
            ok &= f != null && f.Count == 5 && at(f[0], 1.5) && at(f[1], 4.75) && f[1].Text == "two" && at(f[2], 8) && at(f[3], 11) && at(f[4], 20.5) && f[4].Text == "two" && !f[0].Guessed;
            ok &= f != null && line(f, 1.4) == -1 && line(f, 5) == 1 && line(f, 21) == 4 && line(f, 9) == 2 && line(f, 2) == 0 && line(f, 12) == 3;
            // your plain words on a synced source's timing (same number of sung lines), or not at all
            List<Line> r = Parse(Retime("A\n\n[Chorus]\nB", "[00:01.00]x\n[00:02.00]\n[00:03.00]y"));
            ok &= r != null && r.Count == 3 && r[0].Text == "A" && r[1].Text == "" && r[2].Text == "B" && at(r[2], 3) && Retime("A", "[00:01]x\n[00:02]y") == null;
            return (ok ? "PASS" : "FAIL") + " lyrics parse check (every stamp form, [offset:], the line after a seek, your words on synced timing; the cache: whole writes, a cut-short file asked again)";
        }
    }
}
