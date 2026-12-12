// GLASS_PERF_JANK=1 --perf <dir>: where slow frames come from. A dot moves the whole time in a small GPU window; each
// phase adds one suspect (a backdrop screen read every second, its parts alone, a big see-through window animating).
// Each slow frame is split into the UI thread's own work in that frame and the rest (render thread / DWM).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    static class JankPerf
    {
        // A menu-sized GPU glass window with some rows, for the opening test
        sealed class TestPanel : GlassWindow // (only the --perf jank test makes one)
        {
            public TestPanel()
            {
                GpuSeeThrough = true;
                PassOutside = true;
                Topmost = true;
                ShowActivated = false;
                GlassWidth = 300;
                var stack = new System.Windows.Controls.StackPanel { Margin = new Thickness(8) };
                for (int i = 0; i < 12; i++) stack.Children.Add(new System.Windows.Controls.TextBlock { Text = "Row " + i, FontSize = 13.5, Margin = new Thickness(10, 5, 10, 5), Foreground = Theme.Primary });
                Root.Children.Add(stack);
                Root.Height = 380;
                Height = 380 + 2 * Shadow;
            }
        }

        [DllImport("user32.dll")] static extern bool SetWindowDisplayAffinity(IntPtr h, int affinity);
        [DllImport("dwmapi.dll")] static extern int DwmFlush();

        static readonly Stopwatch clock = Stopwatch.StartNew();
        static List<double> gaps, uiWork; static double last, busy, opStart;
        static int gc0, gc1, gc2;

        static void Frame(object s, EventArgs e)
        {
            double now = clock.Elapsed.TotalMilliseconds;
            if (last > 0) { gaps.Add(now - last); uiWork.Add(busy); }
            last = now; busy = 0;
        }

        static void Begin()
        {
            gaps = new List<double>(); uiWork = new List<double>(); last = 0; busy = 0;
            gc0 = GC.CollectionCount(0); gc1 = GC.CollectionCount(1); gc2 = GC.CollectionCount(2);
            CompositionTarget.Rendering += Frame;
        }

        static void End(string phase)
        {
            CompositionTarget.Rendering -= Frame;
            var g = gaps; var u = uiWork;
            if (g.Count == 0) { Perf.Line(phase + ": no frames"); return; }
            var sorted = g.OrderBy(x => x).ToArray();
            int slow = 0, uiBound = 0;
            var at = new List<string>();
            double tt = 0;
            for (int i = 0; i < g.Count; i++) { tt += g[i]; if (g[i] > 25) { slow++; if (u[i] > 12) uiBound++; at.Add(string.Format("{0:F2}s:{1:F0}", tt / 1000, g[i])); } }
            if (at.Count > 0) Perf.Line("   slow frames at (s into the phase : ms): " + string.Join("  ", at));
            Perf.Line(string.Format("{0}: {1:F0} fps; p50 {2:F1}, p95 {3:F1}, max {4:F1} ms; {5} frames over 25 ms ({6} with the UI thread busy > 12 ms, {7} waiting on render/DWM); UI work per frame mean {8:F2} ms; GCs {9}/{10}/{11}",
                phase, g.Count * 1000 / g.Sum(), sorted[sorted.Length / 2], sorted[(int)(sorted.Length * 0.95)], sorted.Last(), slow, uiBound, slow - uiBound, u.Average(),
                GC.CollectionCount(0) - gc0, GC.CollectionCount(1) - gc1, GC.CollectionCount(2) - gc2));
        }

        static Window Box(double w, double h, double left, double top, bool layered, UIElement content)
        {
            var win = new Window { Width = w, Height = h, Left = left, Top = top, WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Topmost = true,
                AllowsTransparency = layered, Background = layered ? (Brush)new SolidColorBrush(Color.FromArgb(200, 30, 30, 36)) : new SolidColorBrush(Color.FromRgb(30, 30, 36)), Content = content };
            win.Show();
            return win;
        }

        public static void Run(string dir)
        {
            Directory.CreateDirectory(dir);
            var d = App.Wpf.Dispatcher;
            d.Hooks.OperationStarted += (s, e) => opStart = clock.Elapsed.TotalMilliseconds;
            d.Hooks.OperationCompleted += (s, e) => busy += clock.Elapsed.TotalMilliseconds - opStart;
            Perf.Line("WPF render tier " + (RenderCapability.Tier >> 16) + " (2 = full GPU); animation frame rate " + App.AnimFps + "; screen DPI x" + App.SystemDpi);

            // the dot, back and forth for the whole run
            var move = new TranslateTransform();
            var probe = Box(220, 30, 0, 140, false, new Ellipse { Width = 10, Height = 10, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, RenderTransform = move });
            move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(0, 200, TimeSpan.FromMilliseconds(1000)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever });

            // the stand-in for a widget: its backdrop is read like a widget's
            Window widget = Box(400, 300, 300, 400, false, null);
            IntPtr wh = new WindowInteropHelper(widget).Handle;
            var rect = new Int32Rect((int)(300 * App.SystemDpi), (int)(400 * App.SystemDpi), (int)(400 * App.SystemDpi), (int)(300 * App.SystemDpi));

            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            DispatcherTimer every = null;
            Action<Action> each = a => { every = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) }; every.Tick += (s, e) => a(); every.Start(); };
            Action stop = () => { if (every != null) every.Stop(); every = null; };
            const int Phase = 8000;

            if (Environment.GetEnvironmentVariable("GLASS_PERF_JANK_MENU") == "1") // a warm menu window opening: the old way (glass read on the UI thread, Show) vs the new (read off it, moved in from off-screen)
            {
                var panel = new TestPanel();
                panel.Left = -30000; panel.Top = 100;
                var place = new Rect(240, 160, panel.Width, panel.Height);
                var oldGlass = new List<double>(); var oldShow = new List<double>(); var newGlass = new List<double>(); var newMove = new List<double>();
                at(1500, () => panel.Show());
                for (int n = 0; n < 6; n++)
                {
                    at(700, () => { panel.Hide(); panel.Left = place.X; panel.Top = place.Y; });
                    at(400, () =>
                    {
                        var sw = Stopwatch.StartNew();
                        panel.Refresh(); oldGlass.Add(sw.Elapsed.TotalMilliseconds); sw.Restart();
                        panel.Show(); panel.UpdateLayout(); oldShow.Add(sw.Elapsed.TotalMilliseconds);
                    });
                    at(700, () => { panel.Left = -30000; }); // parked: still shown, off every screen
                    at(400, () =>
                    {
                        var sw = Stopwatch.StartNew();
                        panel.ReadGlassFor(place, () => { var sw2 = Stopwatch.StartNew(); panel.Left = place.X; panel.Top = place.Y; panel.UpdateLayout(); newMove.Add(sw2.Elapsed.TotalMilliseconds); });
                        newGlass.Add(sw.Elapsed.TotalMilliseconds);
                    });
                }
                at(800, () =>
                {
                    Func<List<double>, string> avg = l => l.Count == 0 ? "-" : l.Skip(1).DefaultIfEmpty(l[0]).Average().ToString("F1") + " ms (max " + l.Max().ToString("F1") + ")";
                    Perf.Line("menu window opening, old way (UI thread): glass read " + avg(oldGlass) + " + Show " + avg(oldShow));
                    Perf.Line("menu window opening, new way (UI thread): start the glass read " + avg(newGlass) + " + move in " + avg(newMove) + " (first opening left out of the averages)");
                    panel.Close();
                });
                at(200, () => { move.BeginAnimation(TranslateTransform.XProperty, null); probe.Close(); widget.Close(); File.WriteAllText(System.IO.Path.Combine(dir, "perf.txt"), Perf.report.ToString()); App.Wpf.Shutdown(); });
            }
            else if (Environment.GetEnvironmentVariable("GLASS_PERF_JANK_DOCK") == "1") // the Dock's magnify: the mouse (its MouseAt, each frame) sweeping across it
            {
                Catalog.LoadAsync(App.Wpf.Dispatcher);
                Events.Start();
                Notify.Peek();
                EventHandler sweep = null;
                DateTime t0 = DateTime.MinValue;
                at(4000, () => { App.Dock = new Dock(); App.Dock.Start(); });
                at(2500, () => Begin());
                at(3000, () => End("dock shown, mouse away"));
                at(100, () =>
                {
                    t0 = DateTime.UtcNow;
                    sweep = (s2, e2) => App.Dock.MouseAt(App.Dock.LayerCenterForShot() + 420 * Math.Sin((DateTime.UtcNow - t0).TotalSeconds * Math.PI));
                    CompositionTarget.Rendering += sweep;
                    Begin();
                });
                at(6000, () => End("dock magnify: the mouse sweeping across it, there and back every 2 s"));
                at(100, () => { CompositionTarget.Rendering -= sweep; App.Dock.MouseGone(); Begin(); });
                at(1500, () => End("dock settling after the mouse left"));
                at(200, () => { move.BeginAnimation(TranslateTransform.XProperty, null); probe.Close(); widget.Close(); File.WriteAllText(System.IO.Path.Combine(dir, "perf.txt"), Perf.report.ToString()); App.Wpf.Shutdown(); });
            }
            else if (Environment.GetEnvironmentVariable("GLASS_PERF_JANK_QUIET") == "1") // (only a long quiet phase: when the stalls come)
            {
                at(1500, () => Begin());
                at(30000, () => End("quiet 30 s: only the dot"));
                at(200, () => { move.BeginAnimation(TranslateTransform.XProperty, null); probe.Close(); widget.Close(); File.WriteAllText(System.IO.Path.Combine(dir, "perf.txt"), Perf.report.ToString()); App.Wpf.Shutdown(); });
            }
            else
            {
            at(1500, () => Begin());
            at(Phase, () => End("1 quiet: only the dot"));
            at(100, () => { Begin(); each(() => Backdrop.CaptureLater(wh, rect, 3, d, bs => { })); });
            at(Phase, () => { stop(); End("2 a widget's backdrop read every 1 s (hidden from capture, 2 DWM flushes, screen read; off the UI thread)"); });
            at(500, () => Begin());
            at(Phase, () => End("3 quiet again"));
            at(100, () => { Begin(); each(() => System.Threading.ThreadPool.QueueUserWorkItem(_ => Backdrop.Capture(wh, rect, false, 3))); });
            at(Phase, () => { stop(); End("4 the screen read alone every 1 s (no hide, no flush)"); });
            at(100, () => { Begin(); each(() => System.Threading.ThreadPool.QueueUserWorkItem(_ => { SetWindowDisplayAffinity(wh, 0x11); DwmFlush(); DwmFlush(); SetWindowDisplayAffinity(wh, 0); })); });
            at(Phase, () => { stop(); End("5 hide-from-capture + 2 DWM flushes alone every 1 s"); });
            Window big = null; RotateTransform spin = null;
            Func<bool, Window> spinner = layered =>
            {
                spin = new RotateTransform();
                var r = new Rectangle { Width = 200, Height = 200, Fill = Brushes.SteelBlue, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = spin };
                var w = Box(900, 560, 800, 200, layered, r);
                spin.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(0, 360, TimeSpan.FromSeconds(2)) { RepeatBehavior = RepeatBehavior.Forever });
                return w;
            };
            at(100, () => { big = spinner(false); Begin(); });
            at(Phase, () => { End("6 a 900x560 GPU window animating"); spin.BeginAnimation(RotateTransform.AngleProperty, null); big.Close(); });
            at(500, () => { big = spinner(true); Begin(); });
            at(Phase, () => { End("7 the same window see-through (AllowsTransparency: copied back by the CPU each frame)"); spin.BeginAnimation(RotateTransform.AngleProperty, null); big.Close(); });
            at(500, () => Begin());
            at(Phase, () => End("8 quiet at the end"));
            at(200, () => { move.BeginAnimation(TranslateTransform.XProperty, null); probe.Close(); widget.Close(); File.WriteAllText(System.IO.Path.Combine(dir, "perf.txt"), Perf.report.ToString()); App.Wpf.Shutdown(); });
            }

            int k = 0;
            var t = new DispatcherTimer(DispatcherPriority.Normal) { Interval = TimeSpan.FromMilliseconds(steps[0].Item1) };
            t.Tick += (s, e) => { t.Stop(); steps[k++].Item2(); if (k < steps.Count) { t.Interval = TimeSpan.FromMilliseconds(steps[k].Item1); t.Start(); } };
            t.Start();
            App.Wpf.Run();
        }
    }
}
