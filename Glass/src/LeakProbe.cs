// Glass.exe --desktop "leakprobe|<file>": which glass-window operation makes shared GPU memory grow (the b31 leak:
// ~200 MB/min while the Now Bar card was open). One glass window per variant, parked off screen, doing one thing every
// 100 ms for 25 s; this process's GPU memory is read before, after, and after a full GC. Off screen unless
// GLASS_LEAKPROBE_ONSCREEN=1. Off screen (b31 build): each redraw kind costs +15 MB once, then nothing; regions and
// display-affinity toggles cost nothing: none of them grows per tick.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    static class LeakProbe
    {
        sealed class Probe : GlassWindow
        {
            public readonly TextBlock Text = new TextBlock { Text = "0", FontSize = 14, Margin = new Thickness(12) };
            public Probe()
            {
                GpuSeeThrough = true; // (as the Now Bar card, menus, Control Center)
                ShowActivated = false; ShowInTaskbar = false;
                GlassWidth = 300;
                Root.Children.Add(Text);
                Root.Height = 320; Height = 320 + 2 * Shadow;
                bool seen = Environment.GetEnvironmentVariable("GLASS_LEAKPROBE_ONSCREEN") == "1"; // (on screen: needs the owner's OK)
                Left = seen ? 40 : -20000; Top = seen ? 200 : 0; // (off screen unless asked)
            }
            public void Shape(double w, bool cut) { PlaceGlassAt(new Rect(0, 0, w, 300), 24, cut); }
            public void Region(double w) { CutTo(new Rect(0, 0, w, 300)); }
            public void Tint(Color c) { GlassTint(c, 0.4, 0); }
        }

        [DllImport("user32.dll")] static extern bool SetWindowDisplayAffinity(IntPtr h, int affinity);

        // GLASS_LEAKRUN=1 with GLASS_MEMTRACE (the on-screen re-run, owner's OK only): timed phases through Glass's own code
        // paths, no mouse or keyboard input. 0-90 s idle with the song pill; 90-210 s the Now Bar card open; 210-270 s
        // Control Center opened and closed 8 times; 270 s the Apps grid, 290 s Mission Control (10 s each); idle to 360 s
        public static void Drive()
        {
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "cc") { DriveCc(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "tiles" || Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "tiles2") { DriveTiles(); return; }
            var steps = new List<Tuple<double, string, Action>>
            {
                Tuple.Create(1.0, "phase 1: idle, song pill", (Action)(() => { })),
                Tuple.Create(90.0, "phase 2: Now Bar card open", (Action)(() => { var b = MenuBar.Current; if (b != null) b.nowBar.OpenForShot(null); })),
                Tuple.Create(210.0, "phase 3: card closed; Control Center x8", (Action)(() => CloseCard())),
            };
            for (int i = 0; i < 8; i++)
            {
                double at = 212 + i * 7.5;
                steps.Add(Tuple.Create(at, "cc open " + (i + 1), (Action)(() => { var b = MenuBar.Current; if (b != null) b.Open("cc"); })));
                steps.Add(Tuple.Create(at + 3.5, "cc close " + (i + 1), (Action)(() => Dropdown.CloseAll())));
            }
            steps.Add(Tuple.Create(270.0, "phase 4: Apps grid open", (Action)(() => App.Launchpad.Toggle())));
            steps.Add(Tuple.Create(280.0, "Apps grid close", (Action)(() => App.Launchpad.Toggle())));
            steps.Add(Tuple.Create(290.0, "Mission Control open", (Action)(() => MissionControl.Toggle())));
            steps.Add(Tuple.Create(300.0, "Mission Control close; idle", (Action)(() => MissionControl.Toggle())));
            steps.Add(Tuple.Create(360.0, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + (st.Item2.StartsWith("phase 2") ? (CardOpen() ? " (open)" : " (DIDN'T OPEN)") : "")); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Control Center's dedicated-memory split (cc-redesign: its own window alone stays flat): 8 opens each way, 20 s apart
        static void DriveCc()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            Action<double, string, Action> eight = (start, what, open) =>
            {
                steps.Add(Tuple.Create(start - 0.1, "phase: " + what, (Action)(() => { })));
                for (int i = 0; i < 8; i++) { double at = start + i * 7.5; steps.Add(Tuple.Create(at, what + " open " + (i + 1), open)); steps.Add(Tuple.Create(at + 3.5, what + " close " + (i + 1), (Action)(() => Dropdown.CloseAll()))); }
            };
            eight(20, "A bar Open(cc)", () => { var b = MenuBar.Current; if (b != null) b.Open("cc"); });
            eight(100, "B plain ControlCenter.Toggle", () => ControlCenter.Toggle());
            eight(180, "C Wi-Fi menu", () => { var b = MenuBar.Current; if (b != null) b.Open("wifi"); });
            eight(260, "D bar Open(cc) again", () => { var b = MenuBar.Current; if (b != null) b.Open("cc"); });
            steps.Add(Tuple.Create(345.0, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + (st.Item2.Contains(" open ") ? " | " + GpuMemory.Detail() : "")); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Which Control Center tile keeps memory per open: the owner's layout, then without some tiles (6 opens each; the
        // test folder's settings copy only, put back at the end)
        static void DriveTiles()
        {
            Settings.NoSave = true; // (the layout changes stay in memory: a run killed midway leaves the file as it was)
            string full = Settings.Get("cc_layout", "");
            Func<string[], string> without = drop => string.Join(",", System.Linq.Enumerable.ToArray(System.Linq.Enumerable.Where(full.Split(','), x => System.Array.IndexOf(drop, x.Split(':')[0]) < 0)));
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle; layout " + full, (Action)(() => { })) };
            Action<double, string, string> six = (start, what, layout) =>
            {
                steps.Add(Tuple.Create(start - 2, "phase: " + what + " (" + layout + ")", (Action)(() => Settings.Set("cc_layout", layout))));
                for (int i = 0; i < 6; i++) { double at = start + i * 7.5; steps.Add(Tuple.Create(at, what + " open " + (i + 1), (Action)(() => ControlCenter.Toggle()))); steps.Add(Tuple.Create(at + 3.5, what + " close " + (i + 1), (Action)(() => Dropdown.CloseAll()))); }
            };
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "tiles2")
            {   // (cc-redesign: studio alone vs display alone, with Dropdown's rebuild / fit counts per open; a warm-up first)
                six(15, "W warm-up, owner's layout", full);
                six(75, "I studio, no display", without(new[] { "display" }));
                six(135, "J display, no studio", without(new[] { "studio" }));
                six(195, "K neither", without(new[] { "studio", "display" }));
            }
            else
            {
                six(15, "E owner's layout", full);
                six(75, "F without saver, nearby", without(new[] { "saver", "nearby" }));
                six(135, "G without media", without(new[] { "media" }));
                six(195, "H without studio, display", without(new[] { "studio", "display" }));
            }
            steps.Add(Tuple.Create(255.0, "end; layout put back", (Action)(() => Settings.Set("cc_layout", full))));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " (rebuilds " + CcPerf.Rebuilds + ", fits " + CcPerf.Fits + ")" + (st.Item2.Contains(" open ") ? " | " + GpuMemory.Detail() : "")); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // The Now Bar's card (private there: read for this test only)
        static object Card() { var b = MenuBar.Current; var f = typeof(NowBar).GetField("card", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance); return b == null || f == null ? null : f.GetValue(b.nowBar); }
        static bool CardOpen() { return Card() != null; }
        static void CloseCard() { var c = Card() as NowCard; if (c != null) c.Collapse(); }

        internal static double Shared()
        {
            string d = GpuMemory.Detail(); double sum = 0; int at = 0;
            while ((at = d.IndexOf("shared ", at, StringComparison.Ordinal)) >= 0) { at += 7; int end = d.IndexOf(" MB", at, StringComparison.Ordinal); double v; if (end > at && double.TryParse(d.Substring(at, end - at), out v)) sum += v; }
            return sum;
        }

        static void Wait(double seconds)
        {
            var f = new DispatcherFrame(); var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(seconds) };
            t.Tick += (s, e) => { t.Stop(); f.Continue = false; }; t.Start(); Dispatcher.PushFrame(f);
        }

        public static string Run(string file)
        {
            var lines = new List<string> { "variant: shared MB before -> after 25 s -> after GC -> after close (this process)" };
            var variants = new List<Tuple<string, Action<Probe, int>>>
            {
                Tuple.Create("idle", (Action<Probe, int>)((p, n) => { })),
                Tuple.Create("text redraw", (Action<Probe, int>)((p, n) => p.Text.Text = n.ToString())),
                Tuple.Create("shape + region (PlaceGlassAt)", (Action<Probe, int>)((p, n) => p.Shape(n % 2 == 0 ? 280 : 300, true))),
                Tuple.Create("shape only (no region)", (Action<Probe, int>)((p, n) => p.Shape(n % 2 == 0 ? 280 : 300, false))),
                Tuple.Create("region only (CutTo)", (Action<Probe, int>)((p, n) => p.Region(n % 2 == 0 ? 280 : 300))),
                Tuple.Create("window resize", (Action<Probe, int>)((p, n) => p.Height = 320 + 2 * GlassWindow.Shadow + (n % 2) * 4)),
                Tuple.Create("tint", (Action<Probe, int>)((p, n) => p.Tint(n % 2 == 0 ? Colors.Red : Colors.Blue))),
                Tuple.Create("display affinity toggle", (Action<Probe, int>)((p, n) => { var h = new System.Windows.Interop.WindowInteropHelper(p).Handle; SetWindowDisplayAffinity(h, 0x11); SetWindowDisplayAffinity(h, 0); })),
                Tuple.Create("backdrop re-read (Refresh)", (Action<Probe, int>)((p, n) => p.Refresh())),
            };
            string only = Environment.GetEnvironmentVariable("GLASS_LEAKPROBE_ONLY");
            foreach (var v in variants)
            {
                if (!string.IsNullOrEmpty(only) && v.Item1.IndexOf(only, StringComparison.OrdinalIgnoreCase) < 0) continue;
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
                var p = new Probe(); p.Show(); Wait(2);
                double before = Shared(); int n = 0;
                var tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
                tick.Tick += (s, e) => { try { v.Item2(p, n++); } catch (Exception ex) { Log.Write(ex); } };
                tick.Start(); Wait(25); tick.Stop();
                double after = Shared();
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect(); Wait(1);
                double gc = Shared();
                p.Close(); Wait(2);
                double closed = Shared();
                lines.Add(string.Format("{0}: {1:F0} -> {2:F0} ({3:+0;-0;0}) -> {4:F0} -> {5:F0}  [{6} ticks]", v.Item1, before, after, after - before, gc, closed, n));
                System.IO.File.WriteAllLines(file, lines);
            }
            return string.Join(Environment.NewLine, lines);
        }
    }
}
