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

        // GLASS_PERF_MENUS=1 too: the v2 Wi-Fi, Bluetooth, Sound and logo menus, each opened and closed (UI stall, frames, a
        // picture of it), and the logo menu's press-and-hold ring filled once (it does nothing at the end). No setting changes.
        static void RunMenus(string dir)
        {
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch held = null;
            var menus = new[] {
                Tuple.Create("wifi", 300.0, (Action<Dropdown>)StatusMenus.WiFi), Tuple.Create("bt", 280.0, (Action<Dropdown>)StatusMenus.Bluetooth),
                Tuple.Create("sound", 300.0, (Action<Dropdown>)StatusMenus.Sound), Tuple.Create("logo", 300.0, (Action<Dropdown>)LogoMenu.Fill), Tuple.Create("focus", 300.0, (Action<Dropdown>)Focus.Menu) };
            string only = Environment.GetEnvironmentVariable("GLASS_PERF_ONLY"); // (one menu: "focus")
            if (!string.IsNullOrEmpty(only)) menus = menus.Where(x => x.Item1 == only).ToArray();
            at(2000, () => { Hooks(); Mem("idle"); Dropdown.MakeSpare(); }); // (as a few seconds after Glass starts)
            foreach (var m in menus)
            {
                var mm = m;
                long fillMs = 0;
                Action<Dropdown> fill = dd => { var sw = Stopwatch.StartNew(); mm.Item3(dd); fillMs = sw.ElapsedMilliseconds; }; // (the menu's own content, apart from making its window)
                Action toggle = () => Dropdown.Toggle(mm.Item1, null, mm.Item2, fill);
                at(700, () => { held = Stopwatch.StartNew(); toggle(); report.AppendLine(mm.Item1 + " menu, first open in this process: held the UI thread " + held.ElapsedMilliseconds + " ms, of which its content " + fillMs + " ms; windows made so far " + Dropdown.Made); });
                at(1500, toggle); // (then opened again, twice: the numbers below are an ordinary open, code and radios already loaded)
                at(700, () => { held = Stopwatch.StartNew(); toggle(); report.AppendLine(mm.Item1 + " menu, second open: held the UI thread " + held.ElapsedMilliseconds + " ms, of which its content " + fillMs + " ms"); });
                at(1500, toggle);
                at(700, () => { Begin(); held = Stopwatch.StartNew(); toggle(); report.AppendLine(mm.Item1 + " menu: opening held the UI thread " + held.ElapsedMilliseconds + " ms, of which its content " + fillMs + " ms; windows made so far " + Dropdown.Made + "; steps: " + Dropdown.OpenSteps); });
                at(1100, () => { End(mm.Item1 + " opening"); report.AppendLine(string.Format("  on screen {0:F0} ms after the click (glass read off the UI thread); moving it in held the UI thread {1:F1} ms", Dropdown.ShownAfterMs, Dropdown.MoveInMs)); ControlCenter.PerfPicture(Path.Combine(dir, "menu-" + mm.Item1 + ".png"), Dropdown.Current); });
                if (mm.Item1 == "logo")
                {
                    at(300, () => { Begin(); LogoMenu.PerfRing(); });
                    at(LogoMenu.HoldMs + 300, () => End("logo hold ring fill"));
                }
                at(300, () => { Begin(); toggle(); });
                at(700, () => End(mm.Item1 + " closing"));
            }
            if (only == "glassmenu") // (round 5: a submenu slides in place; Down, Down, Right opens it, letters filter it, Left goes back)
            {
                var files = new List<GlassMenu.Row>();
                foreach (string f in new[] { "Quarterly report.docx", "Notes.txt", "Holiday photos", "Budget 2027.xlsx", "Slides.pptx", "Readme.md", "Invoice.pdf", "Map.png" }) files.Add(new GlassMenu.Row(f, () => { }));
                Func<List<GlassMenu.Row>> rows = () => new List<GlassMenu.Row> { new GlassMenu.Row("New Window\tCtrl+N", () => { }), new GlassMenu.Row("Recent", files), GlassMenu.Row.Line, new GlassMenu.Row("Quit\tAlt+F4", () => { }) };
                var mid = new System.Windows.Point(System.Windows.SystemParameters.PrimaryScreenWidth / 2 - 100, System.Windows.SystemParameters.PrimaryScreenHeight / 3);
                for (int round = 1; round <= 2; round++)
                {
                    string r = round == 1 ? "first" : "second";
                    at(700, () => { Begin(); held = Stopwatch.StartNew(); GlassMenu.Show(rows(), mid, false, true); report.AppendLine("glass menu, " + r + " open: held the UI thread " + held.ElapsedMilliseconds + " ms"); });
                    at(600, () => { End("glass menu " + r + " opening"); GlassMenu.PerfPress(System.Windows.Input.Key.Down); GlassMenu.PerfPress(System.Windows.Input.Key.Down); });
                    at(300, () => { Begin(); held = Stopwatch.StartNew(); GlassMenu.PerfPress(System.Windows.Input.Key.Right); report.AppendLine("  submenu in: held " + held.ElapsedMilliseconds + " ms"); });
                    at(600, () => { End("  submenu slide in (" + r + ")"); Begin(); GlassMenu.PerfPress(System.Windows.Input.Key.O); });
                    at(600, () => { End("  filter glide (" + r + ")"); Begin(); GlassMenu.PerfPress(System.Windows.Input.Key.Escape); GlassMenu.PerfPress(System.Windows.Input.Key.Left); });
                    at(600, () => { End("  slide back (" + r + ")"); Begin(); GlassMenu.PerfPress(System.Windows.Input.Key.Escape); });
                    at(600, () => End("glass menu " + r + " closing"));
                }
            }
            at(1000, () => Mem("after the menus"));
            at(100, () => { File.WriteAllText(Path.Combine(dir, "perf-menus.txt"), report.ToString()); App.Wpf.Shutdown(); });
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
            if (Environment.GetEnvironmentVariable("GLASS_PERF_MENUS") == "1") { RunMenus(dir); return; }
            // a line a second from a pool thread (so a busy UI thread can't hide it): which step, rebuilds, fits, frames, CPU
            int stepNow = 0;
            var proc = Process.GetCurrentProcess();
            watch = new System.Threading.Timer(_ =>
            {
                try { proc.Refresh(); File.AppendAllText(Path.Combine(dir, "perf-cc-watch.txt"), string.Format("{0:F1}s step {1} rebuilds {2} fits {3} frames {4} cpu {5:F0} ms{6}", clock.Elapsed.TotalSeconds, stepNow, Rebuilds, Fits, frames, proc.TotalProcessorTime.TotalMilliseconds, Environment.NewLine)); } catch { }
            }, null, 1000, 1000);
            Settings.NoSave = true;
            Media.Start();
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch blocked = null;
            TimeSpan cpu = TimeSpan.Zero; Stopwatch wall = null;
            // The shell already makes a spare at idle. Keep the bare-process path for comparison.
            int visibleAt = -1;
            bool withBar = Environment.GetEnvironmentVariable("GLASS_PERF_CC_BAR") == "1";
            if (withBar)
                at(100, () => { LiquidProgram.Prepare(); MenuBar.Current = new MenuBar(); MenuBar.Current.Show(); });
            if (withBar) at(1, ControlCenter.Prefetch);
            if (withBar && Environment.GetEnvironmentVariable("GLASS_PERF_CC_DOCK") == "1")
                at(100, () => { Settings.Set("dock_hidden", ""); App.Dock = new Dock(); App.Dock.Start(); report.AppendLine("dock loaded"); });
            if (Environment.GetEnvironmentVariable("GLASS_PERF_PREWARM") == "1")
                at(100, () =>
                {
                    if (withBar) { Dropdown.ScheduleFirstSpare(); report.AppendLine("shell spare timer armed"); return; }
                    var startup = Stopwatch.StartNew();
                    Dropdown.MakeSpare();
                    report.AppendLine("idle spare preparation: " + startup.ElapsedMilliseconds + " ms UI work");
                });
            at(2000, () => { Hooks(); Mem("idle"); });
            if (withBar && Environment.GetEnvironmentVariable("GLASS_PERF_CC_CANCEL") == "1")
            {
                IntPtr foreground = IntPtr.Zero;
                at(100, () =>
                {
                    foreground = Native.GetForegroundWindow();
                    var from = MenuBar.Current.RightIslandRect();
                    ControlCenter.OpenFrom(from);
                    var panel = Dropdown.Current;
                    bool parked = panel != null && !panel.Showing && !panel.IsActive;
                    ControlCenter.OpenFrom(from);
                    report.AppendLine((parked && Dropdown.Current == null && Native.GetForegroundWindow() == foreground ? "PASS" : "FAIL") + " rapid cancel before capture");
                });
                at(500, () => report.AppendLine((Dropdown.Current == null && Native.GetForegroundWindow() == foreground ? "PASS" : "FAIL") + " late capture did not reactivate"));
            }
            at(100, () =>
            {
                report.AppendLine("music playing when opening: " + (Media.Has && Media.Playing));
                int windows = Dropdown.Made;
                Begin();
                blocked = Stopwatch.StartNew();
                int first = -1;
                perFrame = () =>
                {
                    if (Dropdown.Current != null && Dropdown.Current.Showing && Dropdown.Current.IsLoaded && Dropdown.Current.Body.ActualHeight > 0 && first < 0)
                        first = (int)blocked.ElapsedMilliseconds;
                };
                if (withBar)
                {
                    var from = MenuBar.Current.RightIslandRect();
                    ControlCenter.OpenFrom(from);
                    report.AppendLine("menu bar opening, island morph: " + !from.IsEmpty);
                }
                else ControlCenter.Toggle();
                report.AppendLine("open: Toggle() held the UI thread " + blocked.ElapsedMilliseconds + " ms, adopted spare: " + (windows == Dropdown.Made));
                if (first >= 0) report.AppendLine("visible callback inside Show: " + first);
                ControlCenter.PerfWindow().LayoutUpdated += (s, e) => layouts++;
                perFrame = () =>
                {
                    var panel = Dropdown.Current;
                    if (panel == null || !panel.Showing || panel.Body.ActualHeight <= 0) return;
                    report.AppendLine("first rendering callback with panel on screen: " + blocked.ElapsedMilliseconds + " ms");
                    visibleAt = gaps.Count;
                    perFrame = null;
                };
            });
            at(1200, () =>
            {
                if (visibleAt >= 0 && gaps.Count > visibleAt)
                    report.AppendLine("max gap after first panel callback (ms): " + gaps.Skip(visibleAt).Max().ToString("F1"));
                End("opening");
                report.AppendLine("open steps (ms): " + Dropdown.OpenSteps);
            });
            int firstOpenEnd = steps.Count;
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
            // b29 owner findings: the expanded Power list as drawn; the refresh after a switch press; a volume drag; scrolling
            at(400, () => ControlCenter.PerfUnfold("power"));
            at(900, () => ControlCenter.PerfPicture(Path.Combine(dir, "cc-power.png")));
            at(100, () => ControlCenter.PerfUnfold("power"));
            at(900, () => { Begin(); blocked = Stopwatch.StartNew(); ControlCenter.PerfRefresh(); report.AppendLine("switch refresh (full rebuild, reads again): held the UI thread " + blocked.ElapsedMilliseconds + " ms"); });
            at(600, () => End("switch refresh"));
            double keep = Volume.Level, vv = 0.2, dvv = 0.015; Stopwatch audio = new Stopwatch(); int sets = 0;
            at(300, () => { keep = Volume.Level; Begin(); perFrame = () => { vv += dvv; if (vv > 0.9 || vv < 0.1) dvv = -dvv; audio.Start(); ControlCenter.PerfVolume(vv, keep); audio.Stop(); sets++; }; });
            at(2500, () => { End("volume slider drag (a step every frame, level written back unchanged)"); report.AppendLine(string.Format("  audio call per step: {0:F2} ms mean over {1}", audio.Elapsed.TotalMilliseconds / Math.Max(1, sets), sets)); });
            at(300, () => { ControlCenter.PerfUnfold("sound"); });
            at(900, () => ControlCenter.PerfUnfold("b:appearance"));
            at(900, () =>
            {
                var sv = ((Dropdown)ControlCenter.PerfWindow()).Scroller;
                report.AppendLine(string.Format("scroll: scrollable {0:F0} px", sv.ScrollableHeight));
                Begin();
                int k = 0;
                perFrame = () => { if (++k % 12 == 1 && k < 100) sv.RaiseEvent(new System.Windows.Input.MouseWheelEventArgs(System.Windows.Input.Mouse.PrimaryDevice, Environment.TickCount, k < 50 ? -120 : 120) { RoutedEvent = System.Windows.UIElement.MouseWheelEvent }); };
            });
            at(1800, () => End("scrolling (a wheel notch every 12 frames, in-process event)"));
            at(100, () => ControlCenter.PerfUnfold("sound"));
            at(900, () => { });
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
            if (Environment.GetEnvironmentVariable("GLASS_PERF_CC_OPEN_ONLY") == "1")
                steps.RemoveRange(firstOpenEnd, steps.Count - firstOpenEnd - 1);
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
