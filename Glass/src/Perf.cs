// --perf <dir>: opens the real Apps grid and Mission Control on the screen, one after the other, and writes perf.txt:
// frame gaps (CompositionTarget.Rendering) while each opens, while the grid scrolls and while Mission Control glides,
// and this process's memory before opening and after each closes, and the CPU of the live animations (on, off, after).
// GLASS_PERF_ONLY=<mask> runs just those loops then watches the CPU 40 s; GLASS_PERF_NOLIVE=1 the same timeline without
// them. Changes nothing. A test aid: run it next to the live Glass.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public static class Perf
    {
        internal static readonly StringBuilder report = new StringBuilder(); // (NcwPerf writes here too)
        static List<double> gaps; static double lastFrame; static Stopwatch clock = Stopwatch.StartNew();
        static Action perFrame;

        internal static void Line(string s) { report.AppendLine(s); }

        // UI-thread time spent in named pieces of code (Spotlight's Rebuild, the glass step...): Span(name, start ticks) adds one; Spans() lists count, mean, max
        static readonly Dictionary<string, double[]> spans = new Dictionary<string, double[]>();
        public static bool Spanning; // set by --perf, so the stopwatch reads cost nothing in normal use
        public static long Now() { return Spanning ? Stopwatch.GetTimestamp() : 0; }
        public static void Span(string name, long since)
        {
            if (!Spanning) return;
            double ms = (Stopwatch.GetTimestamp() - since) * 1000.0 / Stopwatch.Frequency;
            double[] v;
            if (!spans.TryGetValue(name, out v)) spans[name] = v = new double[3];
            v[0]++; v[1] += ms; if (ms > v[2]) v[2] = ms;
        }
        internal static void Spans() { foreach (var kv in spans.OrderBy(k => k.Key)) Line(string.Format("span {0}: {1} calls, mean {2:F2} ms, max {3:F1} ms", kv.Key, kv.Value[0], kv.Value[1] / kv.Value[0], kv.Value[2])); spans.Clear(); }
        static void OnFrame(object s, EventArgs e)
        {
            double now = clock.Elapsed.TotalMilliseconds;
            if (gaps != null && lastFrame > 0) gaps.Add(now - lastFrame);
            lastFrame = now;
            if (perFrame != null) perFrame();
        }
        // (frames are watched only inside a phase: a Rendering handler keeps WPF drawing every frame, which would skew the CPU phases)
        internal static void Begin() { gaps = new List<double>(); lastFrame = 0; CompositionTarget.Rendering -= OnFrame; CompositionTarget.Rendering += OnFrame; }
        internal static void End(string phase)
        {
            var g = gaps; gaps = null;
            CompositionTarget.Rendering -= OnFrame;
            if (g == null || g.Count == 0) { Line(phase + ": no frames"); return; }
            var sorted = g.OrderBy(x => x).ToArray();
            Line(string.Format("{0}: {1} frames in {2:F0} ms = {3:F0} fps; gap mean {4:F1}, p95 {5:F1}, p99 {6:F1}, max {7:F1} ms; {9} gaps over 16.7 ms, {8} over 25 ms",
                phase, g.Count, g.Sum(), g.Count * 1000 / g.Sum(), g.Average(), sorted[(int)(sorted.Length * 0.95)], sorted[Math.Min(sorted.Length - 1, (int)(sorted.Length * 0.99))], sorted.Last(), g.Count(x => x > 25), g.Count(x => x > 16.7)));
        }
        internal static void Mem(string when)
        {
            GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
            var p = Process.GetCurrentProcess(); p.Refresh();
            Line(string.Format("memory {0}: private {1:F0} MB, working set {2:F0} MB, managed {4:F0} MB | GPU {3}", when, p.PrivateMemorySize64 / 1048576.0, p.WorkingSet64 / 1048576.0, GpuMemory.Detail(), GC.GetTotalMemory(false) / 1048576.0));
        }

        // The live animations as the bar draws them (same Motion code, same sizes), in a small window at the top left.
        // The music bars: 4 bars fed Motion.BarLevel 30 times a second, like Bars does without sound data.
        static Action<int> LiveDemo()
        {
            var row = new System.Windows.Controls.StackPanel { Orientation = System.Windows.Controls.Orientation.Horizontal, Margin = new System.Windows.Thickness(6) };
            var fill = new System.Windows.Controls.Border { Width = 19, Height = 8, Background = Brushes.LimeGreen, Margin = new System.Windows.Thickness(4) };
            row.Children.Add(fill);
            var arcs = Enumerable.Range(0, 3).Select(i => new System.Windows.Shapes.Ellipse { Width = 6 + 4 * i, Height = 6 + 4 * i, Stroke = Brushes.White, StrokeThickness = 1.5, Margin = new System.Windows.Thickness(2) }).ToArray();
            foreach (var a in arcs) row.Children.Add(a);
            var face = new System.Windows.Controls.Grid { Width = 24, Height = 24, Margin = new System.Windows.Thickness(6, 0, 6, 0) };
            row.Children.Add(face);
            var bars = Enumerable.Range(0, 4).Select(i => new System.Windows.Shapes.Rectangle { Width = 3, Height = 2, Fill = Brushes.White, Margin = new System.Windows.Thickness(1), VerticalAlignment = System.Windows.VerticalAlignment.Center }).ToArray();
            foreach (var b in bars) row.Children.Add(b);
            var w = new System.Windows.Window { Width = 200, Height = 44, Left = 0, Top = 70, WindowStyle = System.Windows.WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true, Background = Brushes.Black, Content = row };
            w.Show();
            var pulse = Motion.Pulse(fill);
            var ring = Motion.Ring(face, Brushes.White);
            var sweep = Motion.Sweep(() => arcs);
            var clock = Stopwatch.StartNew();
            var frames = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1000.0 / Motion.LiveFps) }; // (as Bars: Settings > Animations "Live animations")
            frames.Tick += (s, e) => { for (int i = 0; i < 4; i++) bars[i].Height = 2 + 14 * Motion.BarLevel(i, clock.Elapsed.TotalSeconds); };
            return on => { pulse((on & 1) != 0); sweep((on & 2) != 0); ring((on & 4) != 0); if ((on & 8) != 0) frames.Start(); else frames.Stop(); }; // (bit mask: which ones run)
        }

        // GLASS_PERF_SPOTLIGHT=1 (Program.cs sends --perf here): Spotlight opens, results appear (the glass grows, rows rise in), the chips switch,
        // the selection moves, a search finds nothing (the glass shrinks), and it closes: frame gaps for each
        static void RunSpotlight(string dir)
        {
            Directory.CreateDirectory(dir);
            Catalog.LoadAsync(App.Wpf.Dispatcher);
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch open = null;
            int moves = 0;
            Spanning = true;
            if (Environment.GetEnvironmentVariable("GLASS_PERF_PREWARM") == "1") at(500, () => App.Spotlight.Prewarm());
            at(2500, () => Mem("idle (before opening Spotlight)"));
            at(100, () => { Begin(); open = Stopwatch.StartNew(); App.Spotlight.Toggle(); Line("spotlight: Toggle() blocked the UI thread for " + open.ElapsedMilliseconds + " ms"); });
            at(1200, () => { End("spotlight opening (first 1.2 s)"); Spans(); });
            at(300, () => { Begin(); App.Spotlight.TypeForShot("chr"); });
            at(1300, () => { End("typing 'chr' from the bar: results appear, glass grows"); Spans(); });
            at(300, () => { Begin(); App.Spotlight.TypeForShot("5 km to mi"); });
            at(900, () => { End("typing an answer (maths/units)"); Spans(); });
            at(300, () => { Begin(); App.Spotlight.TypeForShot("a"); });
            at(1300, () => { End("typing 'a': a longer list"); Spans(); });
            for (int c = 1; c <= 3; c++) { int chip = c; at(300, () => { Begin(); App.Spotlight.PerfChip(chip); }); at(800, () => { End("chip " + chip + ": pill slides, list crossfades"); Spans(); }); }
            at(300, () => App.Spotlight.PerfChip(0));
            at(900, () => { Begin(); perFrame = () => { if (++moves % 9 == 0) App.Spotlight.PerfMove(1); }; });
            at(2500, () => { perFrame = null; { End("selection moving down a row every 9 frames, preview pane following"); Spans(); }; });
            at(300, () => { Begin(); App.Spotlight.TypeForShot("zzqxjv"); });
            at(1500, () => { End("typing something with no results: glass shrinks"); Spans(); });
            at(300, () => { Begin(); App.Spotlight.TypeForShot(""); });
            at(1200, () => { End("box emptied: glass shrinks back to the search bar"); Spans(); });
            at(300, () => { Begin(); App.Spotlight.Toggle(); });
            at(900, () => { End("spotlight closing"); Spans(); });
            at(2500, () => Mem("2.5 s after Spotlight closed"));
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            int n = 0;
            Action next = null;
            next = () =>
            {
                if (n >= steps.Count) return;
                var st = steps[n++];
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(st.Item1) };
                t.Tick += (s, e) => { t.Stop(); try { st.Item2(); } catch (Exception ex) { Log.Write(ex); Line("step failed: " + ex.GetType().Name); } next(); };
                t.Start();
            };
            next();
            App.Wpf.Run();
        }

        // alive: a small GPU-drawn window stays open the whole run, like the live Glass's dock and menu bar
        public static void Run(string dir, bool alive = false)
        {
            if (Environment.GetEnvironmentVariable("GLASS_PERF_SURFACES") == "1") { DesktopSurfacePerf.Run(dir); return; }
            if (Environment.GetEnvironmentVariable("GLASS_PERF_JANK") == "1") { JankPerf.Run(dir); return; } // (where slow frames come from: JankPerf.cs)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_CC") == "1") { CcPerf.Run(dir); return; } // (the cc-redesign session's Control Center frame timing)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_NCW") == "1") { NcwPerf.Run(dir); return; } // (the nc-widgets session's own frame-time run)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_LYRICS") == "1") { LyricSources.Probe(dir); return; } // (which lyric sources answer from this PC: LyricSources.cs)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_ISLAND") == "1") { IslandPerf.Run(dir); return; } // (the Now Bar player and the HUD pill: IslandPerf.cs)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_SPOTLIGHT") == "1") { RunSpotlight(dir); return; }
            if (alive)
            {
                var w = new System.Windows.Window { Width = 160, Height = 60, Left = 0, Top = 0, WindowStyle = System.Windows.WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true,
                    Content = new System.Windows.Controls.TextBlock { Text = "perf" } };
                w.Show();
                Line("a small GPU-drawn window stays open (like the dock)");
            }
            Directory.CreateDirectory(dir);
            Catalog.LoadAsync(App.Wpf.Dispatcher);
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            double dir1 = 1;
            Stopwatch open = null;
            at(2500, () => { Line("apps in the grid: " + Catalog.Apps.Count(a => !a.Tool)); Mem("idle (before opening anything)"); });
            // ---- live animations: this process's CPU with all of them running vs none (Settings > Animations "live")
            Action<int> real = LiveDemo(), live = Environment.GetEnvironmentVariable("GLASS_PERF_NOLIVE") == "1" ? (Action<int>)(m => { }) : real; // (=1: the same timeline, loops never started, to compare)
            TimeSpan cpu = TimeSpan.Zero; Stopwatch wall = null;
            Action mark = () => { var p = Process.GetCurrentProcess(); p.Refresh(); cpu = p.TotalProcessorTime; wall = Stopwatch.StartNew(); };
            Action<string> used = what => { var p = Process.GetCurrentProcess(); p.Refresh();
                Line(string.Format("CPU {0}: {1:F2}% of one core over {2:F0} s", what, (p.TotalProcessorTime - cpu).TotalMilliseconds / wall.ElapsedMilliseconds * 100, wall.Elapsed.TotalSeconds)); };
            // GLASS_PERF_GC=1: a full GC right after the loops stop (a stopped Forever clock that keeps WPF drawing until a GC shows here)
            bool gc = Environment.GetEnvironmentVariable("GLASS_PERF_GC") == "1";
            Action stop = () => { live(0); if (gc) { GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect(); } };
            bool settingsOnly = Environment.GetEnvironmentVariable("GLASS_PERF_SETTINGS") == "1";
            if (!settingsOnly) { at(3000, mark); at(15000, () => used("at rest, live animations off")); }
            string[] names = { "charging pulse", "Wi-Fi sweep", "FRIDAY ring", "4 music bars" };
            // GLASS_PERF_SETTINGS=1: Glass Settings opens, its pages build while idle, then page changes as clicks make them
            // (frame gaps for each, and how long the click held the UI thread), then it closes; then exit
            if (Environment.GetEnvironmentVariable("GLASS_PERF_SETTINGS") == "1")
            {
                // control: a small window moves a dot for 0.9 s (what this machine's frames look like with nothing heavy drawing)
                System.Windows.Window probe = null; var dot = new System.Windows.Media.TranslateTransform();
                at(100, () => { probe = new System.Windows.Window { Width = 120, Height = 30, Left = 0, Top = 140, WindowStyle = System.Windows.WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true,
                    Content = new System.Windows.Shapes.Ellipse { Width = 10, Height = 10, Fill = Brushes.White, HorizontalAlignment = System.Windows.HorizontalAlignment.Left, RenderTransform = dot } }; probe.Show(); });
                at(500, () => { Begin(); dot.BeginAnimation(System.Windows.Media.TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 100, TimeSpan.FromMilliseconds(900))); });
                at(1000, () => { End("control: a dot moving in a small window"); probe.Close(); });
                at(100, () => { Begin(); open = Stopwatch.StartNew(); SettingsWindow.Open("General"); Line("settings: Open() held the UI thread " + open.ElapsedMilliseconds + " ms"); });
                at(1200, () => End("settings opening (first 1.2 s)"));
                at(3000, () => Mem("settings open, every page built while idle"));
                foreach (string pg in new[] { "Appearance", "Menu Bar", "Dock", "Desktop and Widgets", "Hot Corners", "Notifications", "Live Activities", "Animations", "Battery and Power", "About", "General" })
                {
                    string name = pg;
                    at(300, () => { Begin(); open = Stopwatch.StartNew(); SettingsWindow.PerfGo(name); Line("settings: to " + name + ", the click held the UI thread " + open.ElapsedMilliseconds + " ms"); });
                    at(900, () => End("settings page change to " + name));
                }
                at(300, () => { Begin(); SettingsWindow.PerfClose(); });
                at(800, () => End("settings closing"));
                at(2500, () => Mem("2.5 s after settings closed"));
                at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            }
            int only; // GLASS_PERF_ONLY=<mask>: just those loops, then the CPU after they stop, then exit (finds a loop that keeps WPF drawing)
            if (Environment.GetEnvironmentVariable("GLASS_PERF_SETTINGS") == "1") { }
            else if (int.TryParse(Environment.GetEnvironmentVariable("GLASS_PERF_ONLY") ?? "", out only))
            {
                at(100, () => { live(only); mark(); });
                at(10000, () => { used("loops " + only + " on"); stop(); });
                for (int k = 1; k <= 8; k++) { int slice = k; at(100, mark); at(5000, () => used("after loops " + only + " stopped, slice " + slice + " of 8")); }
                at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            }
            else
            for (int i = 0; i < 4; i++)
            {
                int one = 1 << i;
                at(100, () => { live(one); mark(); });
                at(10000, () => { used("only the " + names[Array.IndexOf(new[] { 1, 2, 4, 8 }, one)] + " on"); stop(); });
            }
            at(100, () => { live(15); mark(); });
            at(15000, () => { used("all live animations on (charging pulse, Wi-Fi sweep, FRIDAY ring, 4 music bars)"); stop(); });
            for (int k = 1; k <= 4; k++) { int slice = k; at(100, mark); at(5000, () => used("at rest again, live animations off, slice " + slice + " of 4")); }
            // ---- Apps grid
            at(100, () => { Begin(); open = Stopwatch.StartNew(); App.Launchpad.Toggle(); Line("apps grid: Toggle() blocked the UI thread for " + open.ElapsedMilliseconds + " ms"); });
            at(1500, () => End("apps grid opening (first 1.5 s)"));
            at(100, () => { Begin(); perFrame = () => { double before = App.Launchpad.ScrollOffset; App.Launchpad.PerfScroll(16 * dir1); if (App.Launchpad.ScrollOffset == before) dir1 = -dir1; }; });
            at(3000, () => { perFrame = null; End("apps grid scrolling (16 units per frame, bouncing)"); });
            at(100, () => { Begin(); App.Launchpad.Toggle(); });
            at(1000, () => End("apps grid closing"));
            at(1000, () => { Begin(); open = Stopwatch.StartNew(); App.Launchpad.Toggle(); Line("apps grid, 2nd opening (warm): Toggle() blocked the UI thread for " + open.ElapsedMilliseconds + " ms"); });
            at(1500, () => End("apps grid 2nd opening (first 1.5 s)"));
            at(100, () => { App.Launchpad.Toggle(); });
            at(1500, () => Mem("2.5 s after the apps grid closed"));
            at(4000, () => Mem("6.5 s after the apps grid closed"));
            at(8000, () => Mem("14.5 s after the apps grid closed"));
            at(15000, () => Mem("29.5 s after the apps grid closed"));
            // ---- Mission Control
            at(100, () => { Begin(); open = Stopwatch.StartNew(); MissionControl.Toggle(); Line("mission control: Toggle() blocked the UI thread for " + open.ElapsedMilliseconds + " ms"); });
            at(1500, () => End("mission control opening + glide (first 1.5 s)"));
            at(1500, () => { Begin(); MissionControl.Toggle(); });
            at(1000, () => End("mission control closing + glide"));
            at(1500, () => Mem("2.5 s after mission control closed"));
            at(4000, () => Mem("6.5 s after mission control closed"));
            at(8000, () => Mem("14.5 s after mission control closed"));
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            int n = 0;
            Action next = null;
            next = () =>
            {
                if (n >= steps.Count) return;
                var st = steps[n++];
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(st.Item1) };
                t.Tick += (s, e) => { t.Stop(); try { st.Item2(); } catch (Exception ex) { Log.Write(ex); Line("step failed: " + ex.GetType().Name); } next(); };
                t.Start();
            };
            next();
            App.Wpf.Run();
        }
    }
}
