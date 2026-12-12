// GLASS_PERF_CC=1 with --perf <dir> (hooked from Perf.Run): Control Center on the real screen, frame gaps
// (CompositionTarget.Rendering) while it opens, while tiles unfold and fold (Studio Effects, Sound's outputs, Power,
// a round button's choices), while Edit Controls comes and goes, while the Glass slider is dragged (in this test process's
// own settings file only) and while it closes; then memory, and this process's CPU for 10 s after it closed. Changes no
// system setting (no volume, brightness, power mode or camera change). A test aid.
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
    public static class CcPerf
    {
        static readonly StringBuilder report = new StringBuilder();
        static List<double> gaps;
        static List<string> notes; // per frame: UI-thread busy ms / layout passes / GCs since the frame before
        static double busy; static int layouts, gcs0; static Stopwatch op = new Stopwatch();
        static void Hooks()
        {
            var h = App.Wpf.Dispatcher.Hooks;
            h.OperationStarted += (s, e) => op.Restart();
            h.OperationCompleted += (s, e) => { busy += op.Elapsed.TotalMilliseconds; };
        }
        static double last;
        static readonly Stopwatch clock = Stopwatch.StartNew();
        static Action perFrame;
        static int frames;
        internal static int Rebuilds, Fits; // (Dropdown counts them; here, not there: a pool thread reading Dropdown's statics would make its brushes there)
        static System.Threading.Timer watch; // (a field: a local one was collected by the memory step's GC)

        static void OnFrame(object s, EventArgs e)
        {
            frames++;
            double now = clock.Elapsed.TotalMilliseconds;
            if (gaps != null && last > 0) { gaps.Add(now - last); notes.Add(string.Format("{0:F0}/{1}/{2}", busy, layouts, GC.CollectionCount(0) - gcs0)); }
            busy = 0; layouts = 0; gcs0 = GC.CollectionCount(0);
            last = now;
            if (perFrame != null) perFrame();
        }
        static void Begin() { gaps = new List<double>(); notes = new List<string>(); last = 0; CompositionTarget.Rendering -= OnFrame; CompositionTarget.Rendering += OnFrame; }
        static void End(string phase)
        {
            var g = gaps; gaps = null; perFrame = null;
            CompositionTarget.Rendering -= OnFrame;
            if (g == null || g.Count == 0) { report.AppendLine(phase + ": no frames"); return; }
            var s = g.OrderBy(x => x).ToArray();
            report.AppendLine(string.Format("{0}: {1} frames, gap mean {2:F1}, p95 {3:F1}, max {4:F1} ms; {5} over 17 ms, {6} over 25 ms",
                phase, g.Count, g.Average(), s[(int)(s.Length * 0.95)], s.Last(), g.Count(x => x > 17), g.Count(x => x > 25)));
            report.AppendLine("  slow frames (#frame:ms(ui busy ms/layout passes/gen0 GCs)): " + string.Join(" ", g.Select((x, i) => new { x, i }).Where(f => f.x > 17).Select(f => f.i + ":" + f.x.ToString("F0") + "(" + notes[f.i] + ")")));
        }
        static void Mem(string when)
        {
            GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
            var p = Process.GetCurrentProcess(); p.Refresh();
            report.AppendLine(string.Format("memory {0}: private {1:F0} MB, working set {2:F0} MB", when, p.PrivateMemorySize64 / 1048576.0, p.WorkingSet64 / 1048576.0));
        }

        // GLASS_PERF_WARM=1 too: warm panels (Dropdown "Warm panels"). Memory with none, then both prewarmed and hidden, CPU while
        // they're hidden, then Control Center and Notification Center opened warm and (after FreeWarm) cold: UI stall and frames
        static void RunWarm(string dir)
        {
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch held = null; TimeSpan cpu = TimeSpan.Zero; Stopwatch wall = null;
            Action<string, Action> open = (name, toggle) =>
            {
                at(700, () => { Begin(); held = Stopwatch.StartNew(); toggle(); report.AppendLine(name + ": the opening held the UI thread " + held.ElapsedMilliseconds + " ms"); });
                at(900, () => End(name));
                at(100, toggle); // (closes: a warm panel hides)
            };
            Action cc = () => ControlCenter.Toggle();
            Action nc = () => Dropdown.Toggle("nc", null, 380, Notify.Center);
            at(2000, () => { Hooks(); Mem("no panels"); });
            at(100, cc); // (warm after its first opening: opened and closed once, like a first use)
            at(900, cc);
            at(3000, () => { Mem("both warm, hidden"); var p = Process.GetCurrentProcess(); p.Refresh(); cpu = p.TotalProcessorTime; wall = Stopwatch.StartNew(); });
            at(5000, () => { var p = Process.GetCurrentProcess(); p.Refresh(); report.AppendLine(string.Format("CPU with both hidden: {0:F2}% of one core over {1:F0} s", (p.TotalProcessorTime - cpu).TotalMilliseconds / wall.ElapsedMilliseconds * 100, wall.Elapsed.TotalSeconds)); });
            open("CC warm open", cc);
            open("NC warm open", nc);
            open("CC warm open again", cc);
            at(1500, () => { Mem("both warm, after use"); Dropdown.FreeWarm(); });
            at(1500, () => Mem("freed"));
            open("CC cold open", cc);
            open("NC cold open", nc);
            at(1500, () => Mem("after the cold opens (warm again)"));
            at(100, () => { File.WriteAllText(Path.Combine(dir, "perf-warm.txt"), report.ToString()); App.Wpf.Shutdown(); });
            int n = 0;
            Action next = null;
            next = () =>
            {
                if (n >= steps.Count) return;
                var st = steps[n++];
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(st.Item1) };
                t.Tick += (s, e) => { t.Stop(); try { st.Item2(); } catch (Exception ex) { Log.Write(ex); report.AppendLine("step failed: " + ex.GetType().Name); } next(); };
                t.Start();
            };
            next();
            App.Wpf.Run();
        }

        public static void Run(string dir)
        {
            Directory.CreateDirectory(dir);
            if (Environment.GetEnvironmentVariable("GLASS_PERF_WARM") == "1") { RunWarm(dir); return; }
            // a line a second from a pool thread (so a busy UI thread can't hide it): which step, rebuilds, fits, frames, CPU
            int stepNow = 0;
            var proc = Process.GetCurrentProcess();
            watch = new System.Threading.Timer(_ =>
            {
                try { proc.Refresh(); File.AppendAllText(Path.Combine(dir, "perf-cc-watch.txt"), string.Format("{0:F1}s step {1} rebuilds {2} fits {3} frames {4} cpu {5:F0} ms{6}", clock.Elapsed.TotalSeconds, stepNow, Rebuilds, Fits, frames, proc.TotalProcessorTime.TotalMilliseconds, Environment.NewLine)); } catch { }
            }, null, 1000, 1000);
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch blocked = null;
            TimeSpan cpu = TimeSpan.Zero; Stopwatch wall = null;
            at(2000, () => { Hooks(); Mem("idle"); });
            at(100, () => { Begin(); blocked = Stopwatch.StartNew(); ControlCenter.Toggle(); ControlCenter.PerfWindow().LayoutUpdated += (s, e) => layouts++; report.AppendLine("open: Toggle() held the UI thread " + blocked.ElapsedMilliseconds + " ms"); });
            at(1200, () => End("opening"));
            foreach (string id in new[] { "studio", "sound", "power", "b:appearance" })
            {
                string k = id;
                at(600, () => { Begin(); blocked = Stopwatch.StartNew(); ControlCenter.PerfUnfold(k); report.AppendLine(k + " unfold: rebuild held the UI thread " + blocked.ElapsedMilliseconds + " ms"); });
                at(900, () => End(k + " unfolding"));
                at(300, () => { Begin(); ControlCenter.PerfUnfold(k); });
                at(900, () => End(k + " folding"));
            }
            foreach (var f in new[] { Tuple.Create(false, "ring"), Tuple.Create(true, "ring"), Tuple.Create(false, "turn"), Tuple.Create(true, "turn") })
            {
                var ff = f;
                at(400, () => { Begin(); ControlCenter.PerfFlip(ff.Item1, ff.Item2); });
                at(700, () => End("icon flip " + (ff.Item1 ? "on" : "off") + " (" + ff.Item2 + ")"));
            }
            at(400, () => { Begin(); ControlCenter.PerfEdit(true); });
            at(900, () => End("edit controls in"));
            at(300, () => { Begin(); ControlCenter.PerfEdit(false); });
            at(900, () => End("edit controls out"));
            double v = 0.2, dv = 0.02;
            at(300, () => { Begin(); perFrame = () => { v += dv; if (v > 0.9 || v < 0.1) dv = -dv; ControlCenter.PerfGlass(v); }; });
            at(2500, () => End("glass slider drag (a step every frame)"));
            at(300, () => { Begin(); ControlCenter.Toggle(); });
            at(800, () => End("closing"));
            at(1500, () => { Mem("1.5 s after closing"); var p = Process.GetCurrentProcess(); p.Refresh(); cpu = p.TotalProcessorTime; wall = Stopwatch.StartNew(); });
            at(10000, () => { var p = Process.GetCurrentProcess(); p.Refresh(); report.AppendLine(string.Format("CPU after closing: {0:F2}% of one core over {1:F0} s", (p.TotalProcessorTime - cpu).TotalMilliseconds / wall.ElapsedMilliseconds * 100, wall.Elapsed.TotalSeconds)); });
            at(300, () => { Begin(); blocked = Stopwatch.StartNew(); ControlCenter.Toggle(); report.AppendLine("second open (warm): Toggle() held the UI thread " + blocked.ElapsedMilliseconds + " ms"); });
            at(1200, () => End("second opening"));
            at(300, () => ControlCenter.Toggle());
            at(1500, () => Mem("1.5 s after the second close"));
            at(100, () => { report.AppendLine("build ms per tile over the run (" + Rebuilds + " rebuilds): " + string.Join(", ", ControlCenter.MakeMs.OrderByDescending(x => x.Value).Select(x => x.Key + " " + x.Value.ToString("F0")))); File.WriteAllText(Path.Combine(dir, "perf-cc.txt"), report.ToString()); App.Wpf.Shutdown(); });
            int n = 0;
            Action next = null;
            next = () =>
            {
                if (n >= steps.Count) return;
                var st = steps[n++];
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(st.Item1) };
                t.Tick += (s, e) => { t.Stop(); stepNow = n; try { st.Item2(); } catch (Exception ex) { Log.Write(ex); report.AppendLine("step failed: " + ex.GetType().Name); } next(); };
                t.Start();
            };
            next();
            App.Wpf.Run();
        }
    }
}
