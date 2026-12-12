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
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().First(x => x.IsVisible);
            var deck = Deck(d.Body, app);
            UIElement target = fan ? deck.Children[deck.Children.Count - 1] : deck.Children[0];
            target.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left) { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
        }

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
            Dropdown d = Application.Current.Windows.OfType<Dropdown>().FirstOrDefault(x => x.IsVisible);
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
            // ---- Widgets: three on the desktop (this test's own settings), then the gallery
            Widgets ws = null;
            Func<string, Widgets.Kind> kind = key => Widgets.Kinds().First(k => k.Key == key);
            at(500, () => { App.Widgets = ws = new Widgets(); foreach (string key in new[] { "clock", "weather", "batteries" }) ws.Set(kind(key), true); foreach (string key in new[] { "worldclock", "system" }) ws.Set(kind(key), false); });
            at(2500, () => Perf.Mem("3 widgets on the desktop"));
            at(100, () => { Perf.Begin(); held = Stopwatch.StartNew(); WidgetGallery.Open(); time("gallery open (first: makes the previews)"); });
            at(1200, () => { Perf.End("gallery opening"); Heights("gallery open"); });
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
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), report.ToString()); App.Wpf.Shutdown(); });
            Play(steps);
            App.Wpf.Run();
        }
    }
}
