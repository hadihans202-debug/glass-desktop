// GLASS_PERF_ISLAND=1 with --perf <dir> (hooked from Perf.Run): the HUD pill and the music Now Bar on the real screen,
// with frame gaps (CompositionTarget.Rendering) for each animation, and memory before and after. The HUD is fed levels
// directly (the system volume, brightness and keyboard light are never changed). The Now Bar part needs music playing
// (it reads what plays; it never starts, pauses or skips anything); without it, the timer card's morph is measured. A test aid.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public static class IslandPerf
    {
        // Each frame's gap, and the UI thread's own work since the frame before (every dispatcher operation, the render
        // pass included): a slow frame with little UI work was the render thread / DWM, not Glass's code
        static List<double> gaps, ui;
        static double last, busy;
        static long opAt;
        static readonly Stopwatch clock = Stopwatch.StartNew();
        static List<System.Windows.Rect> closingPill;

        static void Frame(object s, EventArgs e)
        {
            double now = clock.Elapsed.TotalMilliseconds;
            if (last > 0) { gaps.Add(now - last); ui.Add(busy); }
            last = now; busy = 0;
            if (closingPill != null) closingPill.Add(NowBar.Current.VisiblePill());
        }

        static void Begin() { gaps = new List<double>(); ui = new List<double>(); last = 0; busy = 0; CompositionTarget.Rendering -= Frame; CompositionTarget.Rendering += Frame; }

        static void End(string phase)
        {
            CompositionTarget.Rendering -= Frame;
            if (gaps == null || gaps.Count == 0) { Perf.Line(phase + ": no frames"); return; }
            var sorted = gaps.OrderBy(x => x).ToArray();
            int over = 0, uiBound = 0;
            for (int i = 0; i < gaps.Count; i++) if (gaps[i] > 16.7) { over++; if (ui[i] > 8) uiBound++; }
            Perf.Line(string.Format("{0}: {1:F0} fps; p50 {2:F1}, p95 {3:F1}, max {4:F1} ms; {5} frames over 16.7 ms ({6} with > 8 ms UI work, {7} render/DWM); UI work per frame mean {8:F2}, max {9:F1} ms",
                phase, gaps.Count * 1000 / gaps.Sum(), sorted[sorted.Length / 2], sorted[(int)(sorted.Length * 0.95)], sorted.Last(), over, uiBound, over - uiBound, ui.Average(), ui.Max()));
            gaps = null;
        }

        public static void Run(string dir)
        {
            Directory.CreateDirectory(dir);
            Perf.Spanning = true;
            var hooks = App.Wpf.Dispatcher.Hooks;
            hooks.OperationStarted += (s, e) => opAt = Stopwatch.GetTimestamp();
            hooks.OperationCompleted += (s, e) => { if (opAt != 0) busy += (Stopwatch.GetTimestamp() - opAt) * 1000.0 / Stopwatch.Frequency; opAt = 0; };
            Media.Start();
            Lyrics.Start();
            var steps = new List<Tuple<int, Action>>();
            Action<int, Action> at = (ms, a) => steps.Add(Tuple.Create(ms, a));

            // a baseline with nothing of this test on screen (the live Glass and the rest of the PC as they are)
            at(1000, () => Begin());
            at(2000, () => End("baseline: nothing of the test on screen"));
            at(100, () => { MenuBar.Current = new MenuBar(); MenuBar.Current.Show(); }); // (the Now Bar lives in it; the HUD sits under it)
            at(1500, () => { var w = Stopwatch.StartNew(); Hud.Prewarm(); Perf.Line("HUD prewarm (as the live app does it in the background after start): " + w.ElapsedMilliseconds + " ms"); });
            at(3000, () => Perf.Mem("menu bar up"));
            at(100, () => Begin());
            at(2000, () => End("baseline: test menu bar up, idle pill (its 4 bars run while music plays)"));
            // ---- HUD: volume shows, a held key (30 steps 33 ms apart: the bar's glide speeds up), mute, then it fades away
            at(100, () => { Begin(); Hud.PerfPop(0, 0.30, false); });
            at(700, () => End("HUD volume: slides down from under the bar"));
            at(100, () => Begin());
            for (int i = 1; i <= 30; i++) { double v = 0.30 + 0.02 * i; at(33, () => Hud.PerfPop(0, v, false)); }
            at(500, () => End("HUD volume key held: 30 steps, 33 ms apart (bar follows, waves step in)"));
            at(100, () => { Begin(); Hud.PerfPop(0, 0.9, true); });
            at(500, () => { Hud.PerfPop(0, 0.9, false); });
            at(500, () => End("HUD mute and unmute (cross, red Mute, dimmed bar)"));
            at(1200, () => Begin());
            at(1000, () => End("HUD fades away (1.5 s after the last step)"));
            // ---- brightness: 16 steps (segments light, rays grow), then the keyboard light, switching kind while it shows
            at(400, () => { Begin(); Hud.PerfPop(1, 0.25, false); });
            for (int i = 1; i <= 10; i++) { double v = 0.25 + 0.075 * i; at(60, () => Hud.PerfPop(1, v, false)); }
            at(500, () => End("HUD brightness: shows, then 10 steps 60 ms apart (segments, rays)"));
            at(100, () => { Begin(); Hud.PerfPop(2, 1 / 3.0, false); });
            at(300, () => Hud.PerfPop(2, 2 / 3.0, false));
            at(300, () => Hud.PerfPop(2, 1, false));
            at(400, () => End("HUD switches to the keyboard light: 3 steps"));
            at(1200, () => Begin());
            at(1000, () => End("HUD fades away"));
            at(300, () => Perf.Mem("after the HUD"));
            // ---- Now Bar
            at(500, () =>
            {
                if (Media.Has && Media.Playing) { Perf.Line("music playing: measuring the music Now Bar"); return; }
                Perf.Line("SKIP music states: nothing playing (start a song and run again); measuring the timer card instead");
            });
            at(100, () =>
            {
                Begin();
                if (Media.Has && Media.Playing) NowBar.Current.Event("music"); // a new song: grows with the title and artist
                else NowBar.Current.OpenForShot("timer");
            });
            at(900, () => End(Media.Has && Media.Playing ? "island grows for a new song (title + artist)" : "timer card opens (morph)"));
            at(1600, () => Begin());
            at(1500, () => End(Media.Has && Media.Playing ? "island shrinks back to the idle pill (art + bars)" : "timer card open"));
            at(100, () => Begin());
            at(2000, () => End(Media.Has && Media.Playing ? "idle pill: 4 bars running" : "timer card open"));
            at(100, () => { Begin(); if (Media.Has && Media.Playing) NowBar.Current.OpenForShot("music"); });
            at(900, () => End(Media.Has && Media.Playing ? "player opens (the pill grows into it)" : "(nothing)"));
            at(100, () => Begin());
            at(2000, () => End(Media.Has && Media.Playing ? "player open: seek bar, lyric line" : "(nothing)"));
            at(100, () =>
            {
                Begin();
                if (Media.Has && Media.Playing) closingPill = new List<System.Windows.Rect> { NowBar.Current.VisiblePill() };
                NowBar.Current.CloseCard();
            });
            at(800, () =>
            {
                End("card closes back into the pill");
                if (closingPill == null) return;
                var samples = closingPill;
                closingPill = null;
                samples.Add(NowBar.Current.VisiblePill());
                double first = samples[0].Width, lastWidth = samples.Last().Width;
                double centre = samples[0].Left + first / 2;
                double drift = samples.Max(r => Math.Abs(r.Left + r.Width / 2 - centre));
                int between = samples.Count(r => r.Width > lastWidth + 1 && r.Width < first - 1);
                bool glide = between > 1 || !Motion.On("island");
                string result = first <= lastWidth + 1 ? "SKIP (title stayed open or already compact)" :
                    glide && drift <= 2 ? "PASS" : "FAIL";
                Perf.Line(string.Format("song close geometry {0}: width {1:F1} to {2:F1} DIP, {3} intermediate frames, max centre drift {4:F1} DIP", result, first, lastWidth, between, drift));
            });
            at(1500, () => Perf.Mem("1.5 s after the card closed"));
            at(100, () =>
            {
                if (!Media.Has || !Media.Playing) return;
                var idle = NowBar.Current.VisiblePill();
                if (!NowBar.Current.OpenMusicHoverForPerf()) { Perf.Line("SKIP music hover: pill busy or song no longer in front"); return; }
                closingPill = new List<System.Windows.Rect> { idle };
                Begin();
            });
            at(1600, () =>
            {
                if (closingPill == null) return;
                End("music hover open and automatic pointer-away close");
                var samples = closingPill;
                closingPill = null;
                double idle = samples[0].Width, peak = samples.Max(r => r.Width), landed = NowBar.Current.VisiblePill().Width;
                bool closed = !NowBar.Current.CardOpen;
                bool ok = closed && peak > idle + 1 && Math.Abs(landed - idle) <= 2;
                Perf.Line(string.Format("music hover return {0}: idle {1:F1}, peak {2:F1}, landed {3:F1} DIP, closed {4}", ok ? "PASS" : "FAIL", idle, peak, landed, closed));
                if (!closed) NowBar.Current.CloseCard();
            });
            at(100, () => { Begin(); if (Media.Has && Media.Playing) NowBar.Current.OpenForShot("music"); });
            at(900, () => End("player opens again (warm)"));
            at(100, () => { Begin(); NowBar.Current.CloseCard(); });
            at(800, () => End("card closes again"));
            at(3000, () => Perf.Mem("3 s after the 2nd close"));
            // the card's opening cost on the UI thread, timed directly (the gaps above are mostly the screen's own): the call
            // itself (window, content, first backdrop read) and the frames after it, 4 warm opens
            for (int k = 1; k <= 4; k++)
            {
                int kk = k;
                at(300, () => { if (!(Media.Has && Media.Playing)) return; Begin(); var w = Stopwatch.StartNew(); NowBar.Current.OpenForShot("music"); Perf.Line("open " + kk + ": the call took " + w.Elapsed.TotalMilliseconds.ToString("F1") + " ms"); });
                at(900, () => End("  open " + kk));
                at(100, () => NowBar.Current.CloseCard());
                at(900, () => { });
            }
            at(100, () => Perf.Spans());
            at(500, () => Perf.Mem("after"));
            at(200, () => { File.WriteAllText(Path.Combine(dir, "perf.txt"), Perf.report.ToString()); App.Wpf.Shutdown(); });

            int n = 0;
            Action next = null;
            next = () =>
            {
                if (n >= steps.Count) return;
                var st = steps[n++];
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(st.Item1) };
                t.Tick += (s, e) => { t.Stop(); try { st.Item2(); } catch (Exception ex) { Log.Write(ex); Perf.Line("step failed: " + ex.GetType().Name); } next(); };
                t.Start();
            };
            next();
            App.Wpf.Run();
        }
    }
}
