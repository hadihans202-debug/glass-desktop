// GLASS_PERF_NCW=1 with --perf <dir> (hooked from Perf.Run): Notification Center and the Widgets gallery on the real
// screen, with frame gaps (CompositionTarget.Rendering) for each animation, and memory before and after. Uses made-up
// notifications only (none of Windows' is read or removed) and its own settings file next to the test exe. A test aid.
// Not measured: dragging a preview (it needs a real mouse; Glass never makes synthetic input).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public static class NcwPerf
    {
        static StringBuilder report { get { return Perf.report; } } // (Perf's frame and memory helpers write there)

        // A click on a deck, as the mouse's would arrive (a WPF event, not input): its "N more" line fans it out, its header folds it
        static void Press(string app, bool fan)
        {
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().First(x => x.Showing);
            var deck = Deck(d.Body, app);
            UIElement target = fan ? deck.Children[deck.Children.Count - 1] : deck.Children[0];
            target.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left) { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
        }

        // The wheel over the open menu, as WPF would route a real notch (a WPF event, not input): Preview first, then the bubble
        static void Wheel(int delta)
        {
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().First(x => x.Showing);
            var a = new MouseWheelEventArgs(Mouse.PrimaryDevice, Environment.TickCount, delta) { RoutedEvent = UIElement.PreviewMouseWheelEvent };
            d.Body.RaiseEvent(a);
            if (!a.Handled) d.Body.RaiseEvent(new MouseWheelEventArgs(Mouse.PrimaryDevice, Environment.TickCount, delta) { RoutedEvent = UIElement.MouseWheelEvent });
        }

        static void Scrolled(string what)
        {
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().FirstOrDefault(x => x.Showing);
            var sv = d == null ? null : LogicalTreeHelper.GetParent(d.Body) as ScrollViewer;
            report.AppendLine(sv == null ? what + ": no scroller" : string.Format("{0}: offset {1:F0} of {2:F0} px", what, sv.VerticalOffset, sv.ScrollableHeight));
        }

        // `n` wheel steps of `delta`, `ms` apart, on the timeline
        static void Spin(Action<int, Action> at, int n, int delta, int ms) { for (int i = 0; i < n; i++) at(ms, () => Wheel(delta)); }

        static Panel Deck(Panel p, string app)
        {
            foreach (UIElement c in p.Children)
            {
                var f = c as Panel;
                if (f == null) continue;
                var key = f.Tag as string;
                if (key != null && key.StartsWith(app + "|")) return f;
                var inner = Deck(f, app);
                if (inner != null) return inner;
            }
            return null;
        }

        // The open menu: its window, its glass and its content heights (the glass must end just under the content)
        static void Heights(string what)
        {
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().FirstOrDefault(x => x.Showing);
            if (d == null) { report.AppendLine(what + ": no menu open"); return; }
            report.AppendLine(string.Format("{0}: window {1:F0}, glass {2:F0}, content {3:F0} (logical px)", what, d.Height - 2 * GlassWindow.Shadow, d.Shown, d.Body.DesiredSize.Height));
        }

        // Timed actions: `ms` to wait, then the action, then the next
        static void Play(List<Tuple<int, Action>> steps)
        {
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
        }

        public static void Run(string dir)
        {
            // it turns widgets on and off in the settings file next to the exe: never on the installed copy's (the owner's layout)
            string pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), pf86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
            if (Settings.Dir.StartsWith(pf, StringComparison.OrdinalIgnoreCase) || (pf86.Length > 0 && Settings.Dir.StartsWith(pf86, StringComparison.OrdinalIgnoreCase)))
            {
                Directory.CreateDirectory(dir);
                File.WriteAllText(Path.Combine(dir, "perf.txt"), "refused: GLASS_PERF_NCW changes widget settings; run it from a test copy, not the installed Glass" + Environment.NewLine);
                return;
            }
            Directory.CreateDirectory(dir);
            if (Environment.GetEnvironmentVariable("GLASS_PERF_GAPS") == "1") { Gaps(dir); return; }
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            Stopwatch held = null;
            Action<string> time = what => report.AppendLine(what + " held the UI thread " + held.ElapsedMilliseconds + " ms (building the content: NC " + Notify.BuildMs + " ms / gallery " + WidgetGallery.BuildMs + " ms, last fill)");

            // made-up notifications: 3 apps today (4, 3 and 1), 1 app earlier (2)
            DateTime now = DateTime.Now;
            var notes = new List<Note>();
            uint id = 900000;
            Action<string, int, double> add = (app, count, hoursAgo) => { for (int i = 0; i < count; i++) notes.Add(new Note { Id = id++, App = app, Aumid = null, Title = app + " message " + (i + 1), Body = "A test line for the frame-time check.", When = now.AddHours(-hoursAgo).AddMinutes(-i) }); };
            add("Test Mail", 4, 0); add("Test Chat", 3, 0.5); add("Test News", 1, 1); add("Test Old", 2, 30);
            Notify.Current = notes.OrderByDescending(x => x.When).ToList();

            at(1500, () => Perf.Mem("idle"));
            // ---- Notification Center
            at(100, () => { Perf.Begin(); held = Stopwatch.StartNew(); Dropdown.Toggle("nc", null, 380, Notify.Center); time("NC open"); });
            at(1000, () => { Perf.End("NC opening"); Heights("NC open"); });
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Press("Test Mail", true); time("NC fan-out click"); });
            at(900, () => { Perf.End("NC deck fan-out (4 cards, rows below slide)"); Heights("NC fanned out"); });
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Press("Test Mail", false); time("NC fold click"); });
            at(1000, () => { Perf.End("NC deck fold (cards fold, rows below slide up)"); Heights("NC folded"); });
            at(300, () => { Perf.Begin(); Dropdown.CloseAll(); });
            at(800, () => Perf.End("NC closing"));
            at(500, () => { Perf.Begin(); held = Stopwatch.StartNew(); Dropdown.Toggle("nc", null, 380, Notify.Center); time("NC 2nd open (warm)"); });
            at(1000, () => Perf.End("NC 2nd opening (warm)"));
            at(300, () => Dropdown.CloseAll());
            // ---- Scrolling a long Notification Center (16 apps): a mouse wheel's notches, then a touchpad's small steps
            at(1200, () => // (after the close has finished: a Toggle while it's closing would close it)
            {
                var many = new List<Note>(notes);
                for (int a = 1; a <= 14; a++) for (int i = 0; i < 2; i++) many.Add(new Note { Id = id++, App = "Test App " + a, Aumid = null, Title = "App " + a + " message " + (i + 1), Body = "A test line for the scroll check.", When = now.AddMinutes(-(a * 10 + i)) });
                Notify.Current = many.OrderByDescending(x => x.When).ToList();
                Dropdown.Toggle("nc", null, 380, Notify.Center);
            });
            at(1200, () => { Heights("NC long"); Perf.Begin(); });
            Spin(at, 8, -120, 70);
            at(700, () => Scrolled("NC after 8 notches down"));
            Spin(at, 8, 120, 70);
            at(700, () => Perf.End("NC scrolling: wheel, 8 notches down and 8 up, 70 ms apart"));
            at(100, () => Perf.Begin());
            Spin(at, 30, -30, 16);
            at(500, () => Scrolled("NC after touchpad down"));
            Spin(at, 30, 30, 16);
            at(500, () => Perf.End("NC scrolling: touchpad, 30 steps of 30 down and up, 16 ms apart"));
            at(300, () => { Dropdown.CloseAll(); Notify.Current = notes.OrderByDescending(x => x.When).ToList(); });
            // ---- Widgets: three on the desktop (this test's own settings), then the gallery
            Widgets ws = null;
            Func<string, Widgets.Kind> kind = key => Widgets.Kinds().First(k => k.Key == key);
            at(500, () => { App.Widgets = ws = new Widgets(); foreach (string key in new[] { "clock", "weather", "batteries" }) ws.Set(kind(key), true); foreach (string key in new[] { "worldclock", "system" }) ws.Set(kind(key), false); });
            at(2500, () => Perf.Mem("3 widgets on the desktop"));
            at(100, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.Open(); time("gallery open (first: makes the previews)"); });
            at(1200, () => { Perf.End("gallery opening"); Heights("gallery open"); Perf.Begin(); });
            Spin(at, 4, -120, 70);
            at(600, () => Scrolled("gallery after 4 notches down"));
            Spin(at, 4, 120, 70);
            at(600, () => Perf.End("gallery scrolling: wheel, 4 notches down and up"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.PerfShelf("System"); time("shelf System click"); });
            at(900, () => { Perf.End("shelf change to System (tiles glide, height changes)"); Heights("gallery, System shelf"); });
            at(300, () => { Perf.Begin(); WidgetGallery.PerfShelf("All"); });
            at(900, () => Perf.End("shelf change back to All"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.PerfSize["worldclock"](2); time("S/M/L click (preview, not on the desktop)"); });
            at(900, () => Perf.End("preview resize M -> L (clip morph + crossfade)"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.PerfSize["clock"](0); time("S/M/L click (widget on the desktop)"); });
            at(900, () => Perf.End("desktop widget resize M -> S (window resizes once, preview morphs)"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); ws.Place(kind("worldclock"), null, 200); time("+ Add click"); });
            at(1200, () => Perf.End("adding World Clock (it appears on the desktop, tiles redraw with FLIP)"));
            TimeSpan cpu = TimeSpan.Zero;
            at(300, () => { Perf.Begin(); cpu = Process.GetCurrentProcess().TotalProcessorTime; ws.Edit(true); });
            at(4000, () => { double used = (Process.GetCurrentProcess().TotalProcessorTime - cpu).TotalMilliseconds; Perf.End("edit mode wiggle, 4 widgets, first 4 s"); report.AppendLine(string.Format("edit mode CPU: {0:F0}% of one core", used / 40)); ws.Edit(false); });
            at(500, () => { Perf.Begin(); Dropdown.CloseAll(); });
            at(800, () => Perf.End("gallery closing"));
            at(500, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.Open(); time("gallery 2nd open (warm)"); });
            at(1200, () => Perf.End("gallery 2nd opening (warm)"));
            at(300, () => Dropdown.CloseAll());
            at(2500, () => Perf.Mem("2.5 s after the gallery closed"));
            // ---- Widgets v3: a drop glides to the grid; weather dropped on the clock stacks them; the wheel flicks; out again
            Func<string, WidgetWindow> win = key => ws.All.First(x => x.Key == key);
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); var b = win("batteries"); b.Left += 37; b.Top += 19; ws.Drop(b); time("drop (snap)"); });
            at(700, () => Perf.End("widget gliding to the grid"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); var w = win("weather"); var c = win("clock"); w.Left = c.Left + 10; w.Top = c.Top + 10; ws.Drop(w); time("drop onto another (stack)"); });
            at(900, () => Perf.End("weather stacked onto the clock"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); ws.Flick(win("weather"), 1); time("stack flick"); });
            at(900, () => Perf.End("stack flick to the clock"));
            at(300, () => { Perf.Begin(); ws.Flick(win("clock"), -1); });
            at(900, () => Perf.End("stack flick back (warm)"));
            at(300, () => { Perf.Begin(); ws.Leave(win("weather"), true); });
            at(900, () => Perf.End("out of the stack"));
            // ---- Desktop Stacks (round 5): the owner's real Desktop piles (names show on screen, nothing logged)
            Func<DesktopStacksWidget> desk = () => (DesktopStacksWidget)win("stacks");
            at(300, () => ws.Set(kind("stacks"), true));
            at(1800, () => { if (desk().FirstPile == null) report.AppendLine("desktop stacks: no files, steps skipped"); });
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); if (desk().FirstPile != null) desk().Expand(desk().FirstPile); time("desktop pile open (fan)"); });
            at(1000, () => Perf.End("desktop pile fanning out along its arc"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); desk().Collapse(); time("desktop pile fold"); });
            at(1000, () => Perf.End("desktop pile folding back"));
            at(300, () => { Perf.Begin(); desk().PerfLand(); });
            at(900, () => Perf.End("a new file landing on its pile (bounce)"));
            at(300, () => ws.Set(kind("stacks"), false));
            // ---- Banners (v2): one comes in, then another from the same app joins it ("+1 more from this app")
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Banner.Pop(new Note { App = "Test Chat", Title = "Test sender", Body = "A test line for the banner check, long enough to wrap onto a second line.", When = DateTime.Now }); time("banner pop"); });
            at(1000, () => Perf.End("banner sliding in"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Banner.Pop(new Note { App = "Test Chat", Title = "Test sender", Body = "A second test line.", When = DateTime.Now }); time("2nd banner from the same app"); });
            at(800, () => Perf.End("banner taking in a 2nd one (+1 more)"));
            // ---- Downloads stack (v2): open, a new sort (FLIP), Quick Look, close. Shows the real Downloads folder (nothing logged)
            at(7000, () => { Perf.Begin(); held = Stopwatch.StartNew(); double dpi = App.SystemDpi; Stack.Toggle(new Rect(SystemParameters.PrimaryScreenWidth * dpi / 2 - 30 * dpi, (SystemParameters.PrimaryScreenHeight - 70) * dpi, 60 * dpi, 60 * dpi)); time("stack open"); });
            at(1000, () => Perf.End("stack opening"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Stack.PerfStep("name"); time("stack sort by Name"); });
            at(800, () => Perf.End("stack new sort (files glide)"));
            at(300, () => { Perf.Begin(); Stack.PerfStep("date"); });
            at(800, () => Perf.End("stack sort back to Date"));
            at(300, () => { Perf.Begin(); held = Stopwatch.StartNew(); Stack.PerfStep("look"); time("Quick Look"); });
            at(1200, () => Perf.End("Quick Look opening (thumbnail read off the UI thread)"));
            at(300, () => { Perf.Begin(); Stack.CloseForShot(); });
            at(800, () => Perf.End("stack and Quick Look closing"));
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            Play(steps);
            App.Wpf.Run();
        }

        // GLASS_PERF_GAPS=1 too (b31 owner report): four cards saved overlapping in one column, as the owner's were. Pictures
        // of the column once they've settled, after the top card grows and after one hides; frame times for both
        static void Gaps(string dir)
        {
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));
            double s = GlassWindow.Shadow, x = 28, y0 = 28 + (MenuBar.Current != null ? MenuBar.BarHeight : 0);
            string[] keys = { "weather", "batteries", "clock", "stacks" };
            double[] ys = { 0, 230, 330, 470 }; // (glass tops: each card overlaps the one above it)
            for (int i = 0; i < keys.Length; i++) { Settings.Set("pos_" + keys[i] + "_x", x - s); Settings.Set("pos_" + keys[i] + "_y", y0 + ys[i] - s); Settings.Set("wsize_" + keys[i], 1); }
            Settings.Set("wstacks", "");
            Widgets ws = null;
            Func<string, WidgetWindow> win = key => ws.All.First(w => w.Key == key);
            // over the apps for the pictures, in Settle's order (lower cards over higher ones); a frame later, the picture
            Action lift = () => { foreach (WidgetWindow w in ws.All.Where(w => w.IsVisible).OrderBy(w => w.Home.Y)) Native.SetWindowPos(w.Handle, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE); };
            Action<string> shot = name =>
            {
                double dpi = App.SystemDpi, bottom = ws.All.Where(w => w.IsVisible).Max(w => w.Top + w.ActualHeight);
                var r = new Int32Rect((int)(x - s), (int)(y0 - s), (int)((288 + 2 * s) * dpi), (int)((bottom - y0 + 2 * s) * dpi));
                r.X = (int)(r.X * dpi); r.Y = (int)(r.Y * dpi);
                var bs = Backdrop.Capture(IntPtr.Zero, r, false, 1);
                if (bs == null) { report.AppendLine(name + ": no picture"); return; }
                var enc = new System.Windows.Media.Imaging.PngBitmapEncoder();
                enc.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(bs));
                using (var f = File.Create(Path.Combine(dir, name + ".png"))) enc.Save(f);
                var glass = ws.All.Where(w => w.IsVisible).OrderBy(w => w.Home.Y).Select(w => new Rect(w.Home.X + s, w.Home.Y + s, w.ActualWidth - 2 * s, w.ActualHeight - 2 * s)).ToList();
                report.AppendLine(name + ": gaps " + string.Join(", ", Enumerable.Range(1, Math.Max(0, glass.Count - 1)).Select(i => (glass[i].Top - glass[i - 1].Bottom).ToString("F0"))) + " px");
            };
            at(500, () => { App.Widgets = ws = new Widgets(); foreach (Widgets.Kind k in Widgets.Kinds()) ws.Set(k, keys.Contains(k.Key)); });
            at(3000, lift);
            at(200, () => shot("gaps-settled"));
            at(300, () => { Perf.Begin(); var f = win("weather").Face; f.Margin = new Thickness(f.Margin.Left, f.Margin.Top, f.Margin.Right, f.Margin.Bottom + 60); });
            at(900, () => { Perf.End("top card 60 px taller: the cards under it glide down"); lift(); });
            at(200, () => shot("gaps-grown"));
            at(300, () => { Perf.Begin(); ws.Set(Widgets.Kinds().First(k => k.Key == "batteries"), false); });
            at(900, () => { Perf.End("a card hidden: the cards under it close up"); lift(); });
            at(200, () => shot("gaps-hidden"));
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            Play(steps);
            App.Wpf.Run();
        }
    }
}
