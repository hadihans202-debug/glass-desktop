// GLASS_MEMTRACE=<file>: a diagnostic trace of where Glass's memory goes while it runs as usual. Every 5 s: GPU memory
// (shared / dedicated, from GpuMemory.Detail), private bytes and the working set; and, whenever it changes, every Glass window
// (its kind, shown or not, where, how big). Only Glass's own windows, never another app's. Off unless the variable is set.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Threading;

namespace Glass
{
    static class MemTrace
    {
        static string file, lastWindows;
        static readonly Stopwatch clock = Stopwatch.StartNew();

        static bool started;
        public static void Start()
        {
            if (started) return; // (one timer, however many bars are made)
            started = true;
            file = Environment.GetEnvironmentVariable("GLASS_MEMTRACE");
            if (string.IsNullOrEmpty(file) || Application.Current == null) return;
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
            t.Tick += (s, e) => Sample();
            t.Start();
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") != null) LeakProbe.Drive(); // (the timed phases: LeakProbe.cs)
        }

        // A phase line in the trace (the leak run's driver)
        public static void Mark(string what)
        {
            if (string.IsNullOrEmpty(file)) return;
            string line = string.Format("---- {0,4:F0}s  {1}", clock.Elapsed.TotalSeconds, what);
            lock (clock) File.AppendAllText(file, line + Environment.NewLine);
        }

        static void Sample()
        {
            var wins = Application.Current.Windows.Cast<Window>().Select(w => string.Format("{0}{1} {2:F0},{3:F0} {4:F0}x{5:F0}",
                w.GetType().Name, w.IsVisible ? "" : "(hidden)", w.Left, w.Top, w.ActualWidth, w.ActualHeight)).OrderBy(x => x).ToList();
            string list = string.Join(" | ", wins);
            bool changed = list != lastWindows;
            lastWindows = list;
            int count = wins.Count, shown = Application.Current.Windows.Cast<Window>().Count(w => w.IsVisible);
            double secs = clock.Elapsed.TotalSeconds;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    string gpu = GpuMemory.Detail();
                    long priv, ws;
                    using (var p = Process.GetCurrentProcess()) { priv = p.PrivateMemorySize64 >> 20; ws = p.WorkingSet64 >> 20; }
                    string line = string.Format("{0,6:F0}s  {1}; private {2} MB, WS {3} MB; windows {4} ({5} shown); bar region cuts {6}", secs, gpu, priv, ws, count, shown, MenuBar.RegionCuts)
                        + (changed ? Environment.NewLine + "        " + list : "");
                    lock (clock) File.AppendAllText(file, line + Environment.NewLine);
                }
                catch (Exception e) { Log.Write("memtrace: " + e.GetType().Name); }
            });
        }
    }
}
