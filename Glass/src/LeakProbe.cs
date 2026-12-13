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
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    static class LeakProbe
    {
        sealed class Probe : GlassWindow
        {
            public readonly TextBlock Text = new TextBlock { Text = "0", FontSize = 14, Margin = new Thickness(12) };
            public Probe() : this(false) { }
            public Probe(bool cache)
            {
                GpuSeeThrough = true; // (as the Now Bar card, menus, Control Center)
                if (cache) CacheGlass = true;
                ShowActivated = false; ShowInTaskbar = false;
                GlassWidth = 300;
                Root.Children.Add(Text);
                Root.Height = 320; Height = 320 + 2 * Shadow;
                bool seen = Environment.GetEnvironmentVariable("GLASS_LEAKPROBE_ONSCREEN") == "1"; // (on screen: needs the owner's OK)
                Left = seen ? 40 : -20000; Top = seen ? 200 : 0; // (off screen unless asked)
            }
            public void Size(double w, double h) { GlassWidth = w; Root.Height = h; Height = h + 2 * Shadow; }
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
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "all") { DriveAll(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "split") { DriveSplit(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "music") { DriveMusic(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "holder") { DriveHolder(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "which") { DriveWhich(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "hold") { DriveHold(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "parts") { DriveParts(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "bar") { DriveBar(); return; }
            if (Environment.GetEnvironmentVariable("GLASS_LEAKRUN") == "lift") { DriveLift(); return; }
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

        // Which window keeps memory (b32 live: shared GPU memory up in 100-500 MB steps, never back): each opened and closed 6
        // times, 6 s apart; every step logs GPU memory per process and the managed heap
        static void DriveAll()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 10;
            Action<string, Action, Action> six = (what, open, close) =>
            {
                steps.Add(Tuple.Create(at - 0.5, "phase: " + what, (Action)(() => { })));
                for (int i = 0; i < 6; i++) { steps.Add(Tuple.Create(at, what + " open " + (i + 1), open)); steps.Add(Tuple.Create(at + 3, what + " close " + (i + 1), close)); at += 6; }
                at += 8;
            };
            Action none = () => { };
            six("Apps grid", () => App.Launchpad.Toggle(), () => App.Launchpad.Toggle());
            six("Mission Control", () => MissionControl.Toggle(), () => MissionControl.Toggle());
            six("music card", () => { var b = MenuBar.Current; if (b != null) b.nowBar.OpenForShot(null); }, () => CloseCard());
            six("Notification Center", () => { var b = MenuBar.Current; if (b != null) b.Open("nc"); }, () => Dropdown.CloseAll());
            six("Settings", () => SettingsWindow.Open(), () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); });
            six("Spotlight", () => App.Spotlight.Toggle(), () => App.Spotlight.Toggle());
            six("Control Center", () => ControlCenter.Toggle(), () => Dropdown.CloseAll());
            steps.Add(Tuple.Create(at + 10, "end", none));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | managed " + (GC.GetTotalMemory(false) >> 20) + " MB | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Settings and the Apps grid kept the most per open (340 and 245 MB): with their animations, then without (the opening
        // scale/fade draws a screen-sized surface); the run is made twice, with clear and with solid glass (solid_glass, at start)
        static void DriveSplit()
        {
            Settings.NoSave = true;
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle; solid glass " + GlassWindow.Solid, (Action)(() => { })) };
            double at = 10;
            Action<string, Action, Action, Action> five = (what, before, open, close) =>
            {
                steps.Add(Tuple.Create(at - 1, "phase: " + what, before));
                for (int i = 0; i < 5; i++) { steps.Add(Tuple.Create(at, what + " open " + (i + 1), open)); steps.Add(Tuple.Create(at + 3, what + " close " + (i + 1), close)); at += 6; }
                at += 8;
            };
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            Action grid = () => App.Launchpad.Toggle();
            five("Settings, animations on", () => Settings.Set("anim", "1"), settingsOpen, settingsClose);
            five("Settings, animations off", () => Settings.Set("anim", "0"), settingsOpen, settingsClose);
            five("Apps grid, animations on", () => Settings.Set("anim", "1"), grid, grid);
            five("Apps grid, animations off", () => Settings.Set("anim", "0"), grid, grid);
            steps.Add(Tuple.Create(at + 5, "end", (Action)(() => Settings.Set("anim", "1"))));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | managed " + (GC.GetTotalMemory(false) >> 20) + " MB | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 6 kept ~250 MB per Apps grid open, run 7 (same build, same opens) nothing: the music playing or not is the suspect.
        // Apps grid and Settings 5x each with the music as it is, then paused (Glass's own media control), then it plays again
        static void DriveMusic()
        {
            Settings.NoSave = true;
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 6; bool wasPlaying = false;
            Action<string, Action, Action> five = (what, open, close) =>
            {
                for (int i = 0; i < 5; i++) { steps.Add(Tuple.Create(at, what + " open " + (i + 1), open)); steps.Add(Tuple.Create(at + 3, what + " close " + (i + 1), close)); at += 6; }
                at += 6;
            };
            Action grid = () => App.Launchpad.Toggle();
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            steps.Add(Tuple.Create(at - 1, "phase: music as it is", (Action)(() => wasPlaying = Media.Playing)));
            five("Apps grid", grid, grid); five("Settings", settingsOpen, settingsClose);
            steps.Add(Tuple.Create(at - 1, "phase: music as it is, Now Bar eq animation off", (Action)(() => Settings.Set("anim_now_bars", "0"))));
            five("Apps grid", grid, grid); five("Settings", settingsOpen, settingsClose);
            steps.Add(Tuple.Create(at - 1, "phase: music paused (eq animation on again)", (Action)(() => { Settings.Clear("anim_now_bars"); if (wasPlaying) Media.Pause(); })));
            at += 3;
            five("Apps grid", grid, grid); five("Settings", settingsOpen, settingsClose);
            steps.Add(Tuple.Create(at, "end: music back as it was", (Action)(() => { if (wasPlaying && !Media.Playing) Media.Toggle(); })));
            steps.Add(Tuple.Create(at + 8, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | managed " + (GC.GetTotalMemory(false) >> 20) + " MB | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // The bar's moving eq drawn in its own layered window (Bars.Lift): still leaking with Settings open? And is the little
        // window exactly over the pill (pictures of the screen around it, the window's place against the element's)
        static void DriveLift()
        {
            var flag = System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance;
            Func<Bars> eq = () => (Bars)typeof(NowBar).GetField("bars", flag).GetValue(MenuBar.Current.nowBar);
            Func<string> where = () =>
            {
                var b = eq(); bool lifted = (bool)typeof(Bars).GetField("lifted", flag).GetValue(b);
                var w = (Window)typeof(Bars).GetField("lift", flag).GetValue(b);
                var bar = Window.GetWindow(b);
                Rect r = b.IsVisible ? b.TransformToAncestor(bar).TransformBounds(new Rect(0, 0, b.ActualWidth, b.ActualHeight)) : Rect.Empty;
                return "lifted " + lifted + (w != null ? string.Format(", window {0:F1},{1:F1} {2:F1}x{3:F1} shown {4}", w.Left, w.Top, w.Width, w.Height, w.IsVisible) : "")
                    + (r.IsEmpty ? "" : string.Format(", bars at {0:F1},{1:F1} {2:F1}x{3:F1}", bar.Left + r.X, bar.Top + r.Y, r.Width, r.Height));
            };
            Action<string> shot = name =>
            {
                var b = eq(); if (!b.IsVisible) return;
                Point p = b.PointToScreen(new Point(0, 0)); Point q = b.PointToScreen(new Point(b.ActualWidth, b.ActualHeight));
                var rect = new Int32Rect((int)p.X - 60, Math.Max(0, (int)p.Y - 20), (int)(q.X - p.X) + 200, (int)(q.Y - p.Y) + 40);
                var bs = Backdrop.Capture(IntPtr.Zero, rect, false, 1);
                if (bs == null) return;
                var enc = new PngBitmapEncoder(); enc.Frames.Add(BitmapFrame.Create(bs));
                using (var f = System.IO.File.Create(System.IO.Path.Combine(System.IO.Path.GetDirectoryName(Environment.GetEnvironmentVariable("GLASS_MEMTRACE")), name + ".png"))) enc.Save(f);
            };
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            var steps = new List<Tuple<double, string, Action>>
            {
                Tuple.Create(1.0, "idle", (Action)(() => { })),
                Tuple.Create(4.0, "lift-a", (Action)(() => shot("lift-a"))),
                Tuple.Create(4.3, "lift-b", (Action)(() => shot("lift-b"))),
                Tuple.Create(5.0, "Settings open", settingsOpen),
            };
            for (int i = 2; i <= 20; i += 2) { int k = i; steps.Add(Tuple.Create(5.0 + k, "Settings open " + k + " s", (Action)(() => { if (k == 6) shot("lift-settings"); }))); }
            steps.Add(Tuple.Create(25.5, "Settings close", settingsClose));
            steps.Add(Tuple.Create(30.0, "Settings closed 5 s", (Action)(() => { })));
            steps.Add(Tuple.Create(32.0, "music paused", (Action)(() => Media.Pause())));
            steps.Add(Tuple.Create(36.0, "paused 4 s (settled: back in the bar)", (Action)(() => shot("settled"))));
            steps.Add(Tuple.Create(37.0, "music again", (Action)(() => { if (!Media.Playing) Media.Toggle(); })));
            steps.Add(Tuple.Create(41.0, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + where() + " | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // KB 4490156: the per-process GPU counters can show growth that isn't real. The whole GPU's shared memory and the
        // PC's free memory and commit, to see whether the growth is
        internal static string Whole()
        {
            try
            {
                double shared = 0;
                var cat = new PerformanceCounterCategory("GPU Adapter Memory");
                foreach (string inst in cat.GetInstanceNames()) using (var c = new PerformanceCounter("GPU Adapter Memory", "Shared Usage", inst, true)) shared += c.NextValue();
                using (var avail = new PerformanceCounter("Memory", "Available MBytes", true))
                using (var commit = new PerformanceCounter("Memory", "Committed Bytes", true))
                    return string.Format("whole GPU shared {0:F0} MB, PC free {1:F0} MB, commit {2:F0} MB", shared / 1048576, avail.NextValue(), commit.NextValue() / 1048576);
            }
            catch (Exception e) { return "whole: " + e.GetType().Name; }
        }

        // Run 15 (bars hold still with a window open): Settings 20 s kept +530 instead of +2590, but +227 at once when the bar's
        // clock turned the minute. A redraw of the bar vs a re-cut of its region, with Settings open and without: 10 of each
        static void DriveBar()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 4;
            var flag = System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance;
            Action redraw = () => { var b = MenuBar.Current; var root = (FrameworkElement)b.Content; root.Opacity = root.Opacity < 1 ? 1 : 0.995; };
            Action recut = () => { var b = MenuBar.Current; typeof(MenuBar).GetField("shaped", flag).SetValue(b, null); typeof(MenuBar).GetMethod("Shape", flag).Invoke(b, null); };
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            Action<string, Action> ten = (what, act) =>
            {
                steps.Add(Tuple.Create(at, "before 10x " + what, (Action)(() => { })));
                for (int i = 0; i < 10; i++) { steps.Add(Tuple.Create(at + 0.5 + i * 0.5, "", act)); }
                steps.Add(Tuple.Create(at + 6.5, "after 10x " + what, (Action)(() => { })));
                at += 8;
            };
            ten("bar redraw, no window open", redraw);
            ten("bar region re-cut, no window open", recut);
            steps.Add(Tuple.Create(at, "Settings open", settingsOpen)); at += 4;
            ten("nothing (Settings open, control)", () => { });
            ten("bar redraw, Settings open", redraw);
            ten("bar region re-cut, Settings open", recut);
            ten("nothing again (Settings open)", () => { });
            steps.Add(Tuple.Create(at, "Settings close", settingsClose));
            steps.Add(Tuple.Create(at + 4, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(50) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); if (st.Item2 != "") MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 11: Settings open + the bar's eq moving: ~140 MB a second. Test windows (bare, or a real glass window, not
        // activated) never grew. Which part of the real Settings window: each variant opened, changed, held 8 s, closed
        [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
        [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
        static void DriveParts()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 5;
            Func<SettingsWindow> cur = () => System.Linq.Enumerable.FirstOrDefault(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows));
            Func<SettingsWindow, Border> backdrop = w => (Border)typeof(GlassWindow).GetField("backdrop", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).GetValue(w);
            Action close = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            var variants = new List<Tuple<string, Action<SettingsWindow>>>
            {
                Tuple.Create("as it is", (Action<SettingsWindow>)(w => { })),
                Tuple.Create("not the foreground window", (Action<SettingsWindow>)(w => SetForegroundWindow(GetShellWindow()))),
                Tuple.Create("glass cache off", (Action<SettingsWindow>)(w => backdrop(w).CacheMode = null)),
                Tuple.Create("glass shader off", (Action<SettingsWindow>)(w => backdrop(w).Effect = null)),
                Tuple.Create("window region off", (Action<SettingsWindow>)(w => Native.SetWindowRgn(new WindowInteropHelper(w).Handle, IntPtr.Zero, true))),
                Tuple.Create("not see-through (frame not extended, black behind)", (Action<SettingsWindow>)(w => { var h = new WindowInteropHelper(w).Handle; var m = new MARGINS(); Native.DwmExtendFrameIntoClientArea(h, ref m); HwndSource.FromHwnd(h).CompositionTarget.BackgroundColor = Colors.Black; })),
                Tuple.Create("as it is, again", (Action<SettingsWindow>)(w => { })),
            };
            foreach (var v in variants)
            {
                var vv = v;
                steps.Add(Tuple.Create(at, "open: " + vv.Item1, (Action)(() => SettingsWindow.Open())));
                steps.Add(Tuple.Create(at + 1.5, "changed: " + vv.Item1, (Action)(() => { var w = cur(); if (w != null) vv.Item2(w); })));
                steps.Add(Tuple.Create(at + 2.5, "start: " + vv.Item1, (Action)(() => { })));
                steps.Add(Tuple.Create(at + 10.5, "after 8 s: " + vv.Item1, (Action)(() => { })));
                steps.Add(Tuple.Create(at + 11, "close", close));
                at += 15;
            }
            steps.Add(Tuple.Create(at, "end", (Action)(() => { })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 10: only the menu bar's eq moving leaks (the desktop widget's: flat). Per frame while a window is open, or per
        // open (its opening animation)? Settings and the Apps grid each held open 20 s (a mark each second), then both opened
        // 4x with animations off, the eq moving throughout
        static void DriveHold()
        {
            Settings.NoSave = true;
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 5;
            Action grid = () => App.Launchpad.Toggle(), none = () => { };
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            Action<string, Action, Action> hold = (what, open, close) =>
            {
                steps.Add(Tuple.Create(at, what + " open", open));
                for (int i = 1; i <= 20; i++) steps.Add(Tuple.Create(at + i, what + " open " + i + " s", none));
                steps.Add(Tuple.Create(at + 20.5, what + " close", close));
                steps.Add(Tuple.Create(at + 25, what + " closed 5 s", none));
                at += 28;
            };
            hold("Settings", settingsOpen, settingsClose);
            hold("Apps grid", grid, grid);
            steps.Add(Tuple.Create(at - 1, "phase: animations off", (Action)(() => Settings.Set("anim", "0"))));
            for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Settings open " + (i + 1), settingsOpen)); steps.Add(Tuple.Create(at + 3, "Settings close " + (i + 1), settingsClose)); at += 6; }
            for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Apps grid open " + (i + 1), grid)); steps.Add(Tuple.Create(at + 3, "Apps grid close " + (i + 1), grid)); at += 6; }
            steps.Add(Tuple.Create(at + 3, "end", (Action)(() => Settings.Clear("anim"))));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + GpuMemory.Detail() + " | " + Whole()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 9: no window's surfaces hold it (a software flip of each freed nothing). Which eq: the menu bar's or the desktop
        // music widget's (it may keep drawing under the Apps grid / Settings). Each one alone moving, the same opens
        static void Freeze(bool menuBar, bool still)
        {
            var made = (List<WeakReference>)typeof(Bars).GetField("made", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static).GetValue(null);
            var watch = typeof(Bars).GetMethod("Watch", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance);
            foreach (var r in made.ToArray())
            {
                var b = r.Target as Bars; if (b == null) continue;
                if ((Window.GetWindow(b) is MenuBar) != menuBar) continue;
                b.Still = still; watch.Invoke(b, null); b.InvalidateVisual();
            }
        }
        static void DriveWhich()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 6;
            Action grid = () => App.Launchpad.Toggle();
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            Action<string, Action> phase = (what, set) =>
            {
                steps.Add(Tuple.Create(at - 1, "phase: " + what, set));
                for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Apps grid open " + (i + 1), grid)); steps.Add(Tuple.Create(at + 3, "Apps grid close " + (i + 1), grid)); at += 6; }
                for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Settings open " + (i + 1), settingsOpen)); steps.Add(Tuple.Create(at + 3, "Settings close " + (i + 1), settingsClose)); at += 6; }
                at += 6;
            };
            phase("only the desktop widget's eq moving", () => { Freeze(true, true); Freeze(false, false); });
            phase("only the menu bar's eq moving", () => { Freeze(false, true); Freeze(true, false); });
            phase("both still", () => { Freeze(false, true); Freeze(true, true); });
            steps.Add(Tuple.Create(at, "end", (Action)(() => { Freeze(false, false); Freeze(true, false); })));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 8: the memory is kept only while music plays with the Now Bar's eq moving (eq still or music paused: flat).
        // Which window holds it: Apps grid and Settings opened 4x each with the eq moving, then every Glass window in turn drawn
        // in software for a moment and back (that frees a window's GPU surfaces), shared memory after each (type names only)
        static void DriveHolder()
        {
            var steps = new List<Tuple<double, string, Action>> { Tuple.Create(1.0, "idle", (Action)(() => { })) };
            double at = 6;
            Action grid = () => App.Launchpad.Toggle();
            Action settingsOpen = () => SettingsWindow.Open(), settingsClose = () => { foreach (var w in System.Linq.Enumerable.ToList(System.Linq.Enumerable.OfType<SettingsWindow>(Application.Current.Windows))) w.Close(); };
            for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Apps grid open " + (i + 1), grid)); steps.Add(Tuple.Create(at + 3, "Apps grid close " + (i + 1), grid)); at += 6; }
            for (int i = 0; i < 4; i++) { steps.Add(Tuple.Create(at, "Settings open " + (i + 1), settingsOpen)); steps.Add(Tuple.Create(at + 3, "Settings close " + (i + 1), settingsClose)); at += 6; }
            at += 4;
            steps.Add(Tuple.Create(at, "eq still from here (the flips measure what is held, not new growth)", (Action)(() => { Settings.NoSave = true; Settings.Set("anim_now_bars", "0"); })));
            at += 4;
            var order = new List<Window>();
            steps.Add(Tuple.Create(at, "windows listed", (Action)(() => { foreach (Window w in Application.Current.Windows) order.Add(w); MemTrace.Mark("windows: " + order.Count); })));
            at += 1;
            for (int i = 0; i < 40; i++)
            {
                int k = i;
                steps.Add(Tuple.Create(at, "flip", (Action)(() =>
                {
                    if (k >= order.Count) return;
                    var w = order[k]; var h = new WindowInteropHelper(w).Handle; var src = h == IntPtr.Zero ? null : HwndSource.FromHwnd(h);
                    if (src == null || src.CompositionTarget == null) return;
                    src.CompositionTarget.RenderMode = RenderMode.SoftwareOnly;
                    var back = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
                    back.Tick += (s, e) => { back.Stop(); src.CompositionTarget.RenderMode = RenderMode.Default; };
                    back.Start();
                })));
                steps.Add(Tuple.Create(at + 1.6, "after flipping #" + (k + 1), (Action)(() => { if (k < order.Count) MemTrace.Mark("  = " + order[k].GetType().Name + (order[k].IsVisible ? " shown " : " hidden ") + (int)order[k].ActualWidth + "x" + (int)order[k].ActualHeight); })));
                at += 2;
            }
            steps.Add(Tuple.Create(at + 1, "end", (Action)(() => Settings.Clear("anim_now_bars"))));
            var clock = Stopwatch.StartNew(); int next = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            t.Tick += (s, e) =>
            {
                while (next < steps.Count && clock.Elapsed.TotalSeconds >= steps[next].Item1)
                {
                    var st = steps[next++];
                    try { st.Item3(); if (st.Item2 != "flip") MemTrace.Mark(st.Item2 + " | playing " + Media.Playing + " | " + GpuMemory.Detail()); }
                    catch (Exception ex) { MemTrace.Mark(st.Item2 + " failed: " + ex.GetType().Name + " " + ex.Message); }
                }
                if (next >= steps.Count) t.Stop();
            };
            t.Start();
        }

        // Run 11: Settings open with the menu bar's eq moving kept ~140 MB a second, all the time it was open; the Apps grid (not
        // see-through) a one-time 220. The leaking windows (Settings, menus, Control Center, Spotlight, the music card) are all
        // GPU see-through, like the bar; the layered desktop widgets never leaked. Here, in a test process beside the live Glass
        // (ON screen: DWM only composes what's shown): a small "bar" redrawn 30x a second + a big static window, which settings
        // of each make it grow. secs per variant
        internal static string Pair(string file, int secs)
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            var lines = new List<string> { "variant (small redrawn + big still): shared MB before -> after " + secs + " s (per minute) -> after close" };
            // kinds: plain, layered, compose (transparent + frame extended), compose+region, extend (frame only), clear (transparent only)
            var variants = new[] {
                "compose+region | compose+region", "compose+region | plain", "compose+region | layered", "compose+region | compose",
                "compose+region | extend", "compose+region | clear", "plain | compose+region", "layered | compose+region", "compose | compose" };
            string only = Environment.GetEnvironmentVariable("GLASS_PAIR_ONLY");
            Rect work = SystemParameters.WorkArea;
            Action<Window, string, double, double> kind = (w, k, wd, ht) =>
            {
                if (k == "layered") w.AllowsTransparency = true;
                w.SourceInitialized += (s, e) =>
                {
                    var h = new WindowInteropHelper(w).Handle;
                    if (k.StartsWith("compose")) SeeThrough.Compose(h);
                    if (k == "clear") HwndSource.FromHwnd(h).CompositionTarget.BackgroundColor = Colors.Transparent;
                    if (k == "extend") { var m = new MARGINS { L = -1, R = -1, T = -1, B = -1 }; Native.DwmExtendFrameIntoClientArea(h, ref m); }
                    if (k == "compose+region") { Int32Rect last = Int32Rect.Empty; SeeThrough.Clip(h, new Rect(4, 4, wd - 8, ht - 8), 2, ref last); }
                };
            };
            foreach (var v in variants)
            {
                if (!string.IsNullOrEmpty(only) && v.IndexOf(only, StringComparison.OrdinalIgnoreCase) < 0) continue;
                var parts = v.Split('|'); string smallKind = parts[0].Trim(), bigKind = parts[1].Trim();
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
                var box = new System.Windows.Shapes.Rectangle { Width = 18, Height = 16, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(20, 8, 0, 0) };
                var small = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true, Width = 200, Height = 32,
                    Left = work.Left + (work.Width - 200) / 2, Top = work.Top + 4, Content = new Grid { Background = new SolidColorBrush(Color.FromArgb(160, 30, 30, 30)), Children = { box } }, Background = Brushes.Transparent };
                var big = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Width = 820, Height = 560,
                    Left = work.Left + (work.Width - 820) / 2, Top = work.Top + (work.Height - 560) / 2, Background = Brushes.Transparent,
                    Content = new Border { Margin = new Thickness(8), CornerRadius = new CornerRadius(18), Background = new SolidColorBrush(Color.FromArgb(200, 40, 40, 48)), Child = new TextBlock { Text = "Glass leak test window", Foreground = Brushes.White, Margin = new Thickness(24) } } };
                kind(small, smallKind, 200, 32); kind(big, bigKind, 820, 560);
                big.Show(); small.Show(); Wait(1.5);
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) }; int k2 = 0;
                t.Tick += (s, e) => box.Height = 8 + (k2++ % 8);
                double before = Shared(); t.Start();
                Wait(secs); t.Stop();
                double after = Shared();
                small.Close(); big.Close(); Wait(2);
                double closed = Shared();
                lines.Add(string.Format("{0}: {1:F0} -> {2:F0} ({3:+0;-0;0}, {4:+0;-0;0}/min) -> closed {5:F0}", v, before, after, after - before, (after - before) * 60 / secs, closed));
                System.IO.File.WriteAllLines(file, lines);
            }
            return string.Join("\n", lines);
        }

        // Pair test: bare windows of every kind stayed flat. The same with a real glass window (Settings' size) as the still one:
        // with and without its cached glass (CacheGlass, as Settings and the menus) and its glass shader
        internal static string Pair2(string file, int secs)
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            var lines = new List<string> { "variant (small plain window redrawn 30x/s + a glass window still): shared MB before -> after " + secs + " s (per minute) -> after close" };
            var variants = new[] { "glass", "glass, cached", "glass, no shader", "glass, cached, no shader", "glass, nothing redrawn", "glass, cached, nothing redrawn" };
            Rect work = SystemParameters.WorkArea;
            foreach (var v in variants)
            {
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
                var box = new System.Windows.Shapes.Rectangle { Width = 18, Height = 16, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(20, 8, 0, 0) };
                var small = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true, Width = 200, Height = 32,
                    Left = work.Left + (work.Width - 200) / 2, Top = work.Top + 4, Content = new Grid { Background = new SolidColorBrush(Color.FromArgb(255, 30, 30, 30)), Children = { box } } };
                var big = new Probe(v.Contains("cached"));
                big.Size(820, 560);
                big.Left = work.Left + (work.Width - big.Width) / 2; big.Top = work.Top + (work.Height - big.Height) / 2;
                if (v.Contains("no shader")) big.Loaded += (s, e) => { var b = (Border)typeof(GlassWindow).GetField("backdrop", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).GetValue(big); b.Effect = null; };
                big.Show(); small.Show(); Wait(2);
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) }; int k2 = 0;
                t.Tick += (s, e) => box.Height = 8 + (k2++ % 8);
                double before = Shared(); if (!v.Contains("nothing")) t.Start();
                Wait(secs); t.Stop();
                double after = Shared();
                small.Close(); big.Close(); Wait(2);
                double closed = Shared();
                lines.Add(string.Format("{0}: {1:F0} -> {2:F0} ({3:+0;-0;0}, {4:+0;-0;0}/min) -> closed {5:F0}", v, before, after, after - before, (after - before) * 60 / secs, closed));
                System.IO.File.WriteAllLines(file, lines);
            }
            return string.Join("\n", lines);
        }

        // nowbar-hud: every present of a GPU see-through window leaks shared GPU memory (a layered window doesn't). Which part of
        // SeeThrough.Compose / Clip does it: off screen, a small box resized every 33 ms in a 400x300 window, secs each
        internal static string Presents(string file, int secs)
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            var lines = new List<string> { "variant: shared MB before -> after " + secs + " s (per minute) -> after close" };
            var variants = new List<Tuple<string, Action<Window, IntPtr>>>
            {
                Tuple.Create("plain window", (Action<Window, IntPtr>)((w, h) => { })),
                Tuple.Create("layered (AllowsTransparency)", (Action<Window, IntPtr>)((w, h) => { })),
                Tuple.Create("transparent background only", (Action<Window, IntPtr>)((w, h) => HwndSource.FromHwnd(h).CompositionTarget.BackgroundColor = Colors.Transparent)),
                Tuple.Create("frame extended only", (Action<Window, IntPtr>)((w, h) => { var m = new MARGINS { L = -1, R = -1, T = -1, B = -1 }; Native.DwmExtendFrameIntoClientArea(h, ref m); })),
                Tuple.Create("transparent + frame extended", (Action<Window, IntPtr>)((w, h) => { HwndSource.FromHwnd(h).CompositionTarget.BackgroundColor = Colors.Transparent; var m = new MARGINS { L = -1, R = -1, T = -1, B = -1 }; Native.DwmExtendFrameIntoClientArea(h, ref m); })),
                Tuple.Create("SeeThrough.Compose (all)", (Action<Window, IntPtr>)((w, h) => SeeThrough.Compose(h))),
                Tuple.Create("Compose + a window region", (Action<Window, IntPtr>)((w, h) => { SeeThrough.Compose(h); Int32Rect last = Int32Rect.Empty; SeeThrough.Clip(h, new Rect(10, 10, 300, 200), 2, ref last); })),
                Tuple.Create("Compose, then software and back to hardware at the end", (Action<Window, IntPtr>)((w, h) => SeeThrough.Compose(h))),
            };
            string only = Environment.GetEnvironmentVariable("GLASS_PRESENTS_ONLY");
            int repeat; if (!int.TryParse(Environment.GetEnvironmentVariable("GLASS_PRESENTS_REPEAT"), out repeat) || repeat < 1) repeat = 1; bool softEnd = Environment.GetEnvironmentVariable("GLASS_PRESENTS_SOFT") == "1";
            var all = new List<Tuple<string, Action<Window, IntPtr>>>();
            for (int r = 0; r < repeat; r++) all.AddRange(variants);
            foreach (var v in all)
            {
                if (!string.IsNullOrEmpty(only) && System.Linq.Enumerable.All(only.Split('|'), o => v.Item1.IndexOf(o, StringComparison.OrdinalIgnoreCase) < 0)) continue;
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
                var box = new System.Windows.Shapes.Rectangle { Width = 18, Height = 16, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(40) };
                var win = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Left = -20000, Top = 0, Width = 400, Height = 300, Content = new Grid { Children = { box } }, Background = Brushes.Transparent };
                if (v.Item1.StartsWith("layered")) win.AllowsTransparency = true;
                win.SourceInitialized += (s, e) => v.Item2(win, new WindowInteropHelper(win).Handle);
                win.Show(); Wait(1.5);
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) }; int k = 0;
                t.Tick += (s, e) => box.Height = 8 + (k++ % 8);
                double before = Shared(); t.Start();
                Wait(secs); t.Stop();
                double after = Shared(), soft = after;
                if (softEnd || v.Item1.Contains("software"))
                {
                    var target = HwndSource.FromHwnd(new WindowInteropHelper(win).Handle).CompositionTarget;
                    target.RenderMode = RenderMode.SoftwareOnly; Wait(1); target.RenderMode = RenderMode.Default; Wait(1.5);
                    soft = Shared();
                }
                win.Close(); Wait(2);
                double closed = Shared();
                lines.Add(string.Format("{0}: {1:F0} -> {2:F0} ({3:+0;-0;0}, {4:+0;-0;0}/min){5} -> closed {6:F0}", v.Item1, before, after, after - before, (after - before) * 60 / secs, soft != after ? " -> after software/hardware " + soft.ToString("F0") : "", closed));
                System.IO.File.WriteAllLines(file, lines);
            }
            return string.Join("\n", lines);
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
