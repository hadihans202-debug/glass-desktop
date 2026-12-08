// Spotlight timers: "timer 10 min", "timer 1h 30m", "timer 90s". One timer at a time; it counts down in a pill in
// the menu bar (click: pause / resume / cancel) and ends with a glass banner and a chime.
using System;
using System.Text.RegularExpressions;
using System.Windows.Threading;

namespace Glass
{
    public static class Countdown
    {
        public static bool Running, Paused;
        public static TimeSpan Total;
        static DateTime end;
        static TimeSpan left; // while paused
        public static event Action Changed;
        static DispatcherTimer tick;

        public static TimeSpan Left { get { return !Running ? TimeSpan.Zero : Paused ? left : end > DateTime.UtcNow ? end - DateTime.UtcNow : TimeSpan.Zero; } }

        // "timer 10 min" -> 10 minutes; null if it isn't a timer request
        public static TimeSpan? Parse(string q)
        {
            Match m = Regex.Match(q.Trim(), @"^timer\s+(?:for\s+)?((?:\d+\s*(?:h|hr|hrs|hours?|m|min|mins|minutes?|s|sec|secs|seconds?)?\s*)+)$", RegexOptions.IgnoreCase);
            if (!m.Success) return null;
            double secs = 0;
            foreach (Match p in Regex.Matches(m.Groups[1].Value, @"(\d+)\s*([a-z]*)", RegexOptions.IgnoreCase))
            {
                double n = double.Parse(p.Groups[1].Value);
                string u = p.Groups[2].Value.ToLowerInvariant();
                secs += u.StartsWith("h") ? n * 3600 : u.StartsWith("s") ? n : n * 60; // a bare number means minutes
            }
            return secs > 0 && secs <= 24 * 3600 ? TimeSpan.FromSeconds(secs) : (TimeSpan?)null;
        }

        public static string Check()
        {
            bool ok = Parse("timer 10 min") == TimeSpan.FromMinutes(10) && Parse("timer 1h 30m") == TimeSpan.FromMinutes(90)
                && Parse("timer 90s") == TimeSpan.FromSeconds(90) && Parse("timer 5") == TimeSpan.FromMinutes(5) && Parse("timers") == null && Parse("chrome") == null;
            return (ok ? "PASS" : "FAIL") + " timer parse check";
        }

        // 0:42, 12:05, 1:02:33 (the one clock format: timers, calls, games, the stopwatch, song times)
        public static string Text(TimeSpan t) { if (t < TimeSpan.Zero) t = TimeSpan.Zero; return t.TotalHours >= 1 ? ((int)t.TotalHours) + ":" + t.Minutes.ToString("00") + ":" + t.Seconds.ToString("00") : ((int)t.TotalMinutes) + ":" + t.Seconds.ToString("00"); }

        public static void Start(TimeSpan t)
        {
            Total = t;
            end = DateTime.UtcNow + t;
            Running = true;
            Paused = false;
            if (tick == null) { tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) }; tick.Tick += (s, e) => Tick(); }
            tick.Start();
            Tell();
        }

        // More time on the running timer, paused or not
        public static void Add(TimeSpan t)
        {
            if (!Running) return;
            if (Paused) left += t; else end += t;
            Total += t;
            Tell();
        }

        public static void Pause(bool pause)
        {
            if (!Running || pause == Paused) return;
            if (pause) left = Left; else end = DateTime.UtcNow + left;
            Paused = pause;
            Tell();
        }

        // Shown now, or once you're out of a game / fullscreen app (banners are held there and this one would be lost)
        static void Done(Note n)
        {
            if (Glass.Focus.GameHold() == null) { Banner.Pop(n); return; }
            var wait = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
            wait.Tick += (s, e) => { if (Glass.Focus.GameHold() != null) return; wait.Stop(); Banner.Pop(n); };
            wait.Start();
        }

        public static void Cancel() { Running = false; if (tick != null) tick.Stop(); Tell(); }

        static void Tick()
        {
            if (Running && !Paused && Left <= TimeSpan.Zero)
            {
                Cancel();
                Done(new Note { App = "Timer", Title = "Timer done", Body = Text(Total) + " timer", When = DateTime.Now });
                try
                {
                    string chime = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), @"Media\Alarm01.wav");
                    if (System.IO.File.Exists(chime)) new System.Media.SoundPlayer(chime).Play(); else System.Media.SystemSounds.Exclamation.Play();
                }
                catch (Exception e) { Log.Write(e); }
                return;
            }
            Tell();
        }

        static void Tell() { if (Changed != null) Changed(); }
    }
}
