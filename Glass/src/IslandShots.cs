// Off-screen pictures of the v6 island (Live activities): each activity compact and expanded, and the split steps, as PNGs.
// Run from a test (reflection: IslandShots.Run(folder)); the sources are faked through Media.Pretend, NowBar's own Pretend
// hooks and, for a few test-only states, reflection. Nothing here runs in normal use; no window is shown.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    static class IslandShots
    {
        const BindingFlags Any = BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;

        static void Put(object o, Type t, string name, object v)
        {
            FieldInfo f = t.GetField(name, Any);
            if (f != null) { f.SetValue(o, v); return; }
            PropertyInfo p = t.GetProperty(name, Any);
            p.GetSetMethod(true).Invoke(o, new[] { v });
        }

        // Lets the island's animations (glides, springs) land before a picture
        static void Pump(int ms)
        {
            var frame = new DispatcherFrame();
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); frame.Continue = false; };
            t.Start();
            Dispatcher.PushFrame(frame);
        }

        static void Save(FrameworkElement e, string file, Brush back, double w, double h)
        {
            if (NowBar.Current != null) typeof(NowBar).GetMethod("EndGrow", Any).Invoke(NowBar.Current, null);
            var host = new Border { Background = back, Width = w, Height = h, Child = new Grid { Children = { e } } };
            e.HorizontalAlignment = HorizontalAlignment.Center; e.VerticalAlignment = VerticalAlignment.Center;
            host.Measure(new Size(w, h)); host.Arrange(new Rect(0, 0, w, h)); host.UpdateLayout();
            var rtb = new RenderTargetBitmap((int)(w * 2), (int)(h * 2), 192, 192, PixelFormats.Pbgra32);
            rtb.Render(host);
            var enc = new PngBitmapEncoder(); enc.Frames.Add(BitmapFrame.Create(rtb));
            using (var fs = File.Create(file)) enc.Save(fs);
            ((Grid)host.Child).Children.Clear();
        }

        public static string Run(string dir)
        {
            Directory.CreateDirectory(dir);
            var wall = new LinearGradientBrush(Color.FromRgb(0x4B, 0x52, 0x9A), Color.FromRgb(0x7A, 0x55, 0xA0), 0);
            var plate = new SolidColorBrush(Color.FromRgb(0x1E, 0x1E, 0x22));
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown }; // (the test has no app of its own)
            Media.Pretend = true; Media.Title = null;
            bool noSave = Settings.NoSave; Settings.NoSave = true; // (the Full scene changes a setting: in memory only, put back after)
            string details = Settings.Get("island_song_details", null);
            var bar = new NowBar();
            bar.Islands = true;
            Type nb = typeof(NowBar);
            var done = new List<string>();
            string callApp = null; DateTime callSince = DateTime.UtcNow;
            Action keepCall = () => { if (callApp == null) return; Put(null, typeof(Calls), "Active", true); Put(null, typeof(Calls), "App", callApp); Put(null, typeof(Calls), "Since", callSince); };
            Action reset = () =>
            {
                callApp = null; Put(null, typeof(Calls), "Active", false);
                if (Countdown.Running) Countdown.Cancel();
                if (LapWatch.Running) LapWatch.Reset();
                Put(bar, nb, "timerDone", false);
                Put(null, typeof(ShareX), "Recording", false); ShareX.RecordingSince = null; Put(bar, nb, "savedUntil", DateTime.MinValue); Put(bar, nb, "savingUntil", DateTime.MinValue);
                Downloads.List.Clear();
                NowBar.PretendLow = null; NowBar.PretendMeeting = null;
                Put(null, nb, "chargeInfo", null); Put(null, nb, "chargeRead", DateTime.UtcNow.AddHours(1)); Put(bar, nb, "chargeUntil", DateTime.MinValue);
                Put(bar, nb, "btUntil", DateTime.MinValue);
                GameSession.Active = false; Put(bar, nb, "gameUntil", DateTime.MinValue);
                Put(bar, nb, "copiedUntil", DateTime.MinValue); Put(bar, nb, "backUntil", DateTime.MinValue); Put(bar, nb, "focusUntil", DateTime.MinValue); GameSession.PlanName = null; GameSession.BackToPlan = null;
                ((Dictionary<string, DateTime>)nb.GetField("since", Any).GetValue(bar)).Clear();
                Put(bar, nb, "moment", null); Put(bar, nb, "pinned", null);
                if (details == null) Settings.Clear("island_song_details"); else Settings.Set("island_song_details", details);
                Media.Title = Media.Artist = Media.Album = null; Media.Playing = false; Media.Shuffle = null; Media.Repeat = null; Media.Duration = TimeSpan.Zero; Media.Art = null; ArtColors.Pretend = null; Bars.PretendLevels = null; Put(bar, nb, "peeking", false); Put(bar, nb, "pillHover", false);
                Privacy.MicApps = new List<string>(); Privacy.CamApps = new List<string>(); Put(null, nb, "milliwatts", 0);
                bar.Update(); Pump(500);
            };
            var scenes = new List<KeyValuePair<string, Action>>
            {
                // the approved music states: idle (cover + bars), a new song (the title over the artist, ~3 s), and hovered
                Scene("music-idle", () => Song()),
                Scene("music-track-change", () => { Song(); Put(bar, nb, "peeking", true); }),
                Scene("music-hover", () => { Song(); Put(bar, nb, "pillHover", true); }),
                Scene("music-full", () => { Song(); Settings.Set("island_song_details", "full"); }),
                Scene("timer", () => Countdown.Start(TimeSpan.FromMinutes(4.5))),
                Scene("timer-last-minute", () => Countdown.Start(TimeSpan.FromSeconds(35))),
                Scene("timer-last-10s", () => Countdown.Start(TimeSpan.FromSeconds(8))),
                Scene("call", () => { callApp = "Microsoft Teams"; callSince = DateTime.UtcNow.AddMinutes(-12).AddSeconds(-34); keepCall(); }),
                Scene("call-waves-and-mic-dot", () => { callApp = "Microsoft Teams"; callSince = DateTime.UtcNow.AddMinutes(-3); keepCall(); bar.Update();
                    var w = (Waves)nb.GetField("waves", Any).GetValue(bar); for (int i = 0; i < 8; i++) w.Set(0.35f, 0.12f);
                    Privacy.MicApps = new List<string> { "Microsoft Teams" }; Privacy.CamApps = new List<string> { "Microsoft Teams" }; }),
                Scene("timer-done", () => Put(bar, nb, "timerDone", true)),
                Scene("recording", () => { Put(null, typeof(ShareX), "Recording", true); ShareX.RecordingSince = DateTime.UtcNow.AddSeconds(-83); }),
                Scene("recording-saved", () => { Put(bar, nb, "savedText", "Saved  \u00B7  48.2 MB"); Put(bar, nb, "savedUntil", DateTime.UtcNow.AddMinutes(5)); }),
                Scene("download", () => Downloads.List.Add(new Downloads.Item { Key = "a", Name = "ubuntu-26.04-desktop.iso", Source = "x", Done = 2600000000, Total = 6100000000, Speed = 38000000 })),
                Scene("download-3-files", () => { foreach (var k in new[] { "a", "b", "c" }) Downloads.List.Add(new Downloads.Item { Key = k, Name = k + ".zip", Source = "x", Done = 40000000, Total = 100000000, Speed = 9000000 }); }),
                Scene("download-done", () => Downloads.List.Add(new Downloads.Item { Key = "d", Name = "report-final.pdf", Source = "x", Done = 1, Total = 1, Finished = true })),
                Scene("lap", () => { LapWatch.Start(); LapWatch.Lap(); Pump(300); LapWatch.Lap(); }),
                Scene("low-battery", () => { NowBar.PretendLow = Tuple.Create(14, (TimeSpan?)TimeSpan.FromMinutes(38)); Put(null, nb, "milliwatts", -9000); Put(null, nb, "wattsRead", DateTime.UtcNow.AddHours(1)); }),
                Scene("battery-5", () => NowBar.PretendLow = Tuple.Create(5, (TimeSpan?)TimeSpan.FromMinutes(9))),
                Scene("charging", () => { Put(null, nb, "milliwatts", 23000); Put(null, nb, "wattsRead", DateTime.UtcNow.AddHours(1)); Put(null, nb, "chargeInfo", Tuple.Create(62, 80, (TimeSpan?)TimeSpan.FromMinutes(25))); Put(bar, nb, "plugSeen", false); }),
                Scene("bluetooth", () => bar.Connected("Pixel Buds Pro", 80)),
                Scene("meeting-soon", () => NowBar.PretendMeeting = new Calendar.Event { Uid = "m1", Title = "Design review", Start = DateTime.Now.AddMinutes(6), End = DateTime.Now.AddMinutes(36), Location = "", Link = "https://meet.example/abc" }),
                Scene("meeting-now", () => NowBar.PretendMeeting = new Calendar.Event { Uid = "m2", Title = "Design review", Start = DateTime.Now.AddSeconds(-2), End = DateTime.Now.AddMinutes(30), Location = "", Link = "https://meet.example/abc" }),
                Scene("game", () => { GameSession.Active = true; GameSession.Mode = "Turbo"; GameSession.PlanName = "Turbo"; GameSession.Since = DateTime.UtcNow.AddMinutes(-42); GameSession.Name = "Forza Horizon 6"; Put(bar, nb, "wasGame", true); Put(bar, nb, "gameUntil", DateTime.UtcNow.AddMinutes(5)); }),
                Scene("game-back", () => { GameSession.BackToPlan = "Silent"; Put(bar, nb, "backUntil", DateTime.UtcNow.AddMinutes(5)); }),
                Scene("focus", () => { Put(bar, nb, "focusText", "Work"); Put(bar, nb, "focusUntil", DateTime.UtcNow.AddMinutes(5)); }),
                Scene("focus-held", () => { Put(bar, nb, "focusText", "4 notifications held back"); Put(bar, nb, "focusUntil", DateTime.UtcNow.AddMinutes(5)); }),
                Scene("copied", () => { Put(bar, nb, "copiedText", "Copied  \u00B7  \u201Chttps://example.com/…\u201D"); Put(bar, nb, "copiedUntil", DateTime.UtcNow.AddMinutes(5)); }),
            };
            scenes.Insert(0, Scene("warmup", () => Countdown.Start(TimeSpan.FromMinutes(1)))); // (the first picture of a run comes out empty)
            foreach (var sc in scenes)
            {
                try
                {
                    reset();
                    sc.Value();
                    keepCall(); bar.Update(); Pump(2000); keepCall(); bar.Update(); Pump(300);
                    Save(bar.Capsule, Path.Combine(dir, "compact-" + sc.Key + ".png"), wall, 420, 90);
                    done.Add(sc.Key + Clearance(bar));
                }
                catch (Exception e) { done.Add(sc.Key + " FAILED " + e.GetType().Name + ": " + e.Message); }
            }
            // the split: one, two (a bubble), four (+2 on the bubble), and the bubbles fanned out
            try
            {
                reset();
                callApp = "Discord"; callSince = DateTime.UtcNow.AddMinutes(-3); keepCall();
                bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-1.png"), wall, 420, 90); done.Add("split-1" + Clearance(bar));
                Countdown.Start(TimeSpan.FromMinutes(9));
                keepCall(); bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-2.png"), wall, 420, 90); done.Add("split-2" + Clearance(bar));
                Downloads.List.Add(new Downloads.Item { Key = "a", Name = "a.zip", Source = "x", Done = 1, Total = 4, Speed = 1000000 });
                Put(bar, nb, "copiedText", "Copied  \u00B7  Image"); Put(bar, nb, "copiedUntil", DateTime.UtcNow.AddMinutes(5));
                keepCall(); bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-3-plus.png"), wall, 420, 90); done.Add("split-3-plus" + Clearance(bar));
                keepCall(); bar.Update(); nb.GetMethod("Fan", Any).Invoke(bar, new object[] { true }); Pump(900);
                Save(bar.Capsule, Path.Combine(dir, "split-4-fanned.png"), wall, 420, 90); done.Add("split-4-fanned" + Clearance(bar));
                nb.GetMethod("Fan", Any).Invoke(bar, new object[] { false });
                done.Add("split");
            }
            catch (Exception e) { done.Add("split FAILED " + e.GetType().Name + ": " + e.Message); }
            // expanded: each card's content on a dark plate (the real card's frosted glass needs the screen behind it)
            foreach (string kind in new[] { "music", "call", "timer", "recording", "download", "stopwatch", "calendar", "battery", "charging", "bluetooth", "game" })
            {
                try
                {
                    reset();
                    switch (kind)
                    {
                        case "music": Song(); Media.Album = "Album"; Media.Duration = TimeSpan.FromSeconds(195); Put(null, typeof(Media), "position", TimeSpan.FromSeconds(72));
                            Put(null, typeof(Media), "positionAt", DateTime.UtcNow); Media.Shuffle = false; Media.Repeat = global::Windows.Media.MediaPlaybackAutoRepeatMode.List; break;
                        case "call": callApp = "Microsoft Teams"; callSince = DateTime.UtcNow.AddMinutes(-12); keepCall(); break;
                        case "timer": Countdown.Start(TimeSpan.FromMinutes(4.5)); break;
                        case "recording": Put(null, typeof(ShareX), "Recording", true); ShareX.RecordingSince = DateTime.UtcNow.AddSeconds(-83); break;
                        case "download": Downloads.List.Add(new Downloads.Item { Key = "a", Name = "ubuntu-26.04-desktop.iso", Source = "x", Done = 2600000000, Total = 6100000000, Speed = 38000000 }); Downloads.List.Add(new Downloads.Item { Key = "b", Name = "report-final.pdf", Source = "x", Done = 1, Total = 1, Finished = true }); break;
                        case "stopwatch": LapWatch.Start(); LapWatch.Lap(); Pump(300); LapWatch.Lap(); break;
                        case "calendar": NowBar.PretendMeeting = new Calendar.Event { Uid = "m1", Title = "Design review", Start = DateTime.Now.AddMinutes(6), End = DateTime.Now.AddMinutes(36), Location = "", Link = "https://meet.example/abc" }; break;
                        case "battery": NowBar.PretendLow = Tuple.Create(14, (TimeSpan?)TimeSpan.FromMinutes(38)); break;
                        case "charging": Put(null, nb, "chargeInfo", Tuple.Create(62, 80, (TimeSpan?)TimeSpan.FromMinutes(25))); Put(bar, nb, "plugSeen", false); break;
                        case "bluetooth": bar.Connected("Pixel Buds Pro", 80); break;
                        case "game": GameSession.Active = true; GameSession.Mode = "Turbo"; GameSession.PlanName = "Turbo"; GameSession.Since = DateTime.UtcNow.AddMinutes(-42); GameSession.Name = "Forza Horizon 6"; Put(bar, nb, "wasGame", true); Put(bar, nb, "gameUntil", DateTime.UtcNow.AddMinutes(5)); break;
                    }
                    bar.Update(); Pump(400);
                    var card = new NowCard(bar, new Rect(600, 6, 200, 32), kind, false);
                    var content = (FrameworkElement)typeof(NowCard).GetField("content", Any).GetValue(card);
                    ((Panel)content.Parent).Children.Remove(content);
                    content.BeginAnimation(UIElement.OpacityProperty, null); content.Opacity = 1; content.Height = double.NaN; content.Clip = null;
                    var refresh = typeof(NowCard).GetField("refresh", Any).GetValue(card) as Action;
                    keepCall(); if (refresh != null) refresh();
                    Pump(300);
                    var clip = content.Clip as RectangleGeometry; // (the card's morph: how much of it shows, the same rect it gives the glass)
                    string shown = clip != null ? " clip " + Math.Round(clip.Rect.Height, 1) + " of " + Math.Round(content.ActualHeight, 1) : "";
                    content.Clip = null; // (its open morph re-clips it each frame; off screen it never ends)
                    Save(new Border { Background = plate, CornerRadius = new CornerRadius(22), Padding = new Thickness(4), Child = content }, Path.Combine(dir, "expanded-" + kind + ".png"), wall, 420, 300);
                    card.Close();
                    done.Add("expanded " + kind + shown);
                }
                catch (Exception e) { done.Add("expanded " + kind + " FAILED " + e.GetType().Name + ": " + e.Message + " at " + string.Join(" < ", e.StackTrace.Split('\n').Take(6).Select(x => x.Trim()))); }
            }
            File.Delete(Path.Combine(dir, "compact-warmup.png"));
            reset();
            Media.Pretend = false; Settings.NoSave = noSave;
            return string.Join("\n", done);
        }

        static KeyValuePair<string, Action> Scene(string name, Action a) { return new KeyValuePair<string, Action>(name, a); }

        // Every pill at 28 and 24 px (the regular and compact floating islands), each with its clearance check
        public static string Sizes(string dir)
        {
            FieldInfo style = typeof(MenuBar).GetField("testStyle", Any), compact = typeof(MenuBar).GetField("compact", Any);
            object was = compact.GetValue(null);
            var r = new List<string>();
            try
            {
                style.SetValue(null, "islands");
                foreach (bool c in new[] { false, true })
                {
                    compact.SetValue(null, c);
                    r.Add("== " + MenuBar.PillTall + " px ==");
                    r.Add(Run(Path.Combine(dir, ((int)MenuBar.PillTall).ToString())));
                }
            }
            finally { style.SetValue(null, null); compact.SetValue(null, was); }
            return string.Join("\n", r);
        }

        // The owner's rule: nothing within 4 px of a pill's top or bottom (3 on 24 px pills), at least 10 px at its ends, no text
        // cut off (its own width over its MaxWidth shows as "…", that's allowed); "" when clear, else what's too close
        static string Clearance(NowBar bar)
        {
            var nb = typeof(NowBar);
            var pill = (Border)nb.GetField("pill", Any).GetValue(bar);
            var row = (Panel)nb.GetField("row", Any).GetValue(bar);
            var mini = (Border)nb.GetField("mini", Any).GetValue(bar);
            double room = pill.ActualHeight >= 26 ? 4 : 3;
            var bad = new List<string>();
            Action<FrameworkElement, FrameworkElement, string, bool> check = (holder, e, name, ends) =>
            {
                if (e.Visibility != Visibility.Visible || e.ActualWidth <= 0 || holder.Visibility != Visibility.Visible) return;
                Rect b = e.TransformToAncestor(holder).TransformBounds(new Rect(0, 0, e.ActualWidth, e.ActualHeight));
                if (e is TextBlock) { var t = (TextBlock)e; double ink = t.FontSize * 1.0; b = new Rect(b.X, b.Y + (b.Height - ink) / 2, b.Width, ink); } // (the letters, not the line box)
                if (b.Top < room - 0.6 || b.Bottom > holder.ActualHeight - room + 0.6) bad.Add(name + " " + Math.Round(b.Top, 1) + ".." + Math.Round(b.Bottom, 1) + " of " + holder.ActualHeight);
                if (ends && (b.Left < 9.5 || b.Right > holder.ActualWidth - 9.5)) bad.Add(name + " x " + Math.Round(b.Left, 1) + ".." + Math.Round(b.Right, 1) + " of " + Math.Round(holder.ActualWidth, 1));
            };
            int i = 0;
            if (pill.ActualWidth > pill.ActualHeight + 1) // (a round pill with just its icon has no ends to pad)
                foreach (FrameworkElement e in row.Children) check(pill, e, e.GetType().Name + i++, true);
            var badge = nb.GetField("badge", Any).GetValue(bar);
            if (mini.Child is Panel) foreach (FrameworkElement e in ((Panel)mini.Child).Children) if (e != badge) check(mini, e, "mini." + e.GetType().Name, false); // (the "+N" badge sits on the corner by design)
            return bad.Count == 0 ? "  ok" : "  TOO CLOSE: " + string.Join("; ", bad);
        }

        // The music card's GPU memory (the b31 leak: ~200 MB/min while it was open): the real card with the mock song, parked
        // off screen as a hover card (it takes no focus), open `secs` per variant; this process's shared GPU memory before,
        // after, after a GC and after closing. Variants turn one live piece on at a time
        public static string CardLeak(string file, int secs)
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            Media.Pretend = true;
            // the eq on its own steady motion, not the sound (music paused mid-run stopped the "moving" eq redrawing): in memory only
            bool noSave = Settings.NoSave; Settings.NoSave = true; string sound = Settings.Get("music_bars_sound", null); Settings.Set("music_bars_sound", "0");
            var bar = new NowBar(); bar.Islands = true;
            // the bar in a window of its own, off screen too (the card reads the pill's place on screen)
            var host = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Left = -20000, Top = 0, Width = 600, Height = 60, Content = bar.Capsule };
            host.Show();
            Func<double> shared = LeakProbe.Shared;
            var lines = new List<string> { "variant: shared MB before -> after " + secs + " s (per minute) -> after GC -> after close" };
            var lyric = new List<Lyrics.Line>();
            for (int i = 0; i < 120; i++) lyric.Add(new Lyrics.Line { At = TimeSpan.FromSeconds(i * 1.5), Text = "line number " + i + " of the words being sung" });
            var variants = new List<Tuple<string, Action<NowCard>>>
            {
                Tuple.Create("card as now (eq moving, no lyrics)", (Action<NowCard>)(c => { })),
                Tuple.Create("card eq still", (Action<NowCard>)(c => { foreach (var b in Find<Bars>(c)) b.Still = true; })),
                Tuple.Create("card eq moving again (after the first-time costs)", (Action<NowCard>)(c => { })),
                Tuple.Create("bisect: eq moving, the glass shader effect removed", (Action<NowCard>)(c => { foreach (var u in Find<UIElement>(c)) if (u.Effect != null) u.Effect = null; })),
                Tuple.Create("bisect: eq still, a plain 18x16 box redrawn each 33 ms instead", (Action<NowCard>)(c => {
                    foreach (var b in Find<Bars>(c)) b.Still = true;
                    var box = Find<Bars>(c).First(); var p = (Panel)VisualTreeHelper.GetParent(box);
                    var r = new System.Windows.Shapes.Rectangle { Width = 18, Height = 16, Fill = Brushes.White }; p.Children.Add(r);
                    var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) }; int k = 0;
                    t.Tick += (s, e) => { if (!c.IsVisible) { t.Stop(); return; } r.Height = 8 + (k++ % 8); }; t.Start(); })),
                Tuple.Create("+ lyrics (a new line each 1.5 s, words lighting)", (Action<NowCard>)(c => Lyrics.Current = lyric)),
                Tuple.Create("+ tint glide every tick (the b31 Wash bug)", (Action<NowCard>)(c => { var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) }; int k = 0;
                    t.Tick += (s, e) => { if (!c.IsVisible) { t.Stop(); return; } typeof(GlassWindow).GetMethod("GlassTint", Any).Invoke(c, new object[] { Color.FromRgb(120, (byte)(40 + k++ % 2), 160), 0.45, 450 }); }; t.Start(); })),
            };
            string only = Environment.GetEnvironmentVariable("GLASS_CARDLEAK_ONLY");
            foreach (var v in variants)
            {
                if (!string.IsNullOrEmpty(only) && v.Item1.IndexOf(only, StringComparison.OrdinalIgnoreCase) < 0) continue;
                Song(); Media.Album = "Album"; Media.Duration = TimeSpan.FromMinutes(4); Put(null, typeof(Media), "position", TimeSpan.FromSeconds(10)); Put(null, typeof(Media), "positionAt", DateTime.UtcNow);
                Bars.PretendLevels = null; Lyrics.Current = null;
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect();
                var card = new NowCard(bar, new Rect(600, 6, 200, 26), "music", true);
                bool seen = Environment.GetEnvironmentVariable("GLASS_CARDLEAK_ONSCREEN") == "1"; // (on screen: needs the owner's OK; off screen nothing grew)
                if (!seen) { card.Left = -20000; card.Top = 0; }
                card.ShowActivated = false; // (activated, it closes the moment it loses focus)
                if (Environment.GetEnvironmentVariable("GLASS_CARDLEAK_LAYERED") == "1") card.AllowsTransparency = true; // (bisect: WPF's own see-through window instead of the GPU one)
                var away = (DispatcherTimer)typeof(NowCard).GetField("away", Any).GetValue(card); // (the hover card closes when the mouse is away)
                card.ContentRendered += (s, e) => away.Stop(); // (after the card's own handler started it)
                card.Show(); Pump(1500); away.Stop();
                v.Item2(card);
                Pump(1500); away.Stop();
                double before = shared(); string wholeBefore = LeakProbe.Whole(); // (KB 4490156: the per-process counter can show growth that isn't real)
                var hold = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(200) }; hold.Tick += (s, e) => away.Stop(); hold.Start();
                Pump(secs * 1000); hold.Stop();
                double after = shared(); string wholeAfter = LeakProbe.Whole();
                GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect(); Pump(1000);
                double gc = shared();
                card.Close(); Pump(2000);
                double closed = shared();
                lines.Add(string.Format("{0}: {1:F0} -> {2:F0} ({3:+0;-0;0}, {4:+0;-0;0}/min) -> {5:F0} -> {6:F0}", v.Item1, before, after, after - before, (after - before) * 60 / secs, gc, closed));
                lines.Add("   before: " + wholeBefore + "; after: " + wholeAfter);
                File.WriteAllLines(file, lines);
            }
            Media.Pretend = false; Lyrics.Current = null; host.Content = null; host.Close();
            if (sound == null) Settings.Clear("music_bars_sound"); else Settings.Set("music_bars_sound", sound);
            Settings.NoSave = noSave;
            return string.Join("\n", lines);
        }

        // The song pill's eq, off screen, on the real music and sound: how often it ticks, how far each bar moves, what the sound
        // gives it, and the process's CPU (nothing logged but numbers: no titles)
        public static bool OldCurve; // (the before build drew sqrt for the sound too: set it to measure that one)
        public static string EqProbe(int secs)
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            Media.Start(); Pump(2500);
            if (!Media.Playing) return "SKIP eq probe: no music playing";
            var bars = new Bars(4) { Width = 16, Height = 12 };
            var host = new Window { WindowStyle = WindowStyle.None, ShowInTaskbar = false, ShowActivated = false, Left = -20000, Top = 0, Width = 60, Height = 40, Content = bars };
            host.Show(); Pump(1500);
            var frames = (DispatcherTimer)typeof(Bars).GetField("frames", Any).GetValue(bars);
            var shown = (double[])typeof(Bars).GetField("shown", Any).GetValue(bars);
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var gaps = new List<double>(); var px = new List<double[]>(); var bands = new List<float[]>();
            double last = -1;
            var onField = typeof(Bars).GetField("on", Any);
            Func<double, double> height = lv => Math.Max(2.875, 12 * (0.15 + 0.85 * ((bool)onField.GetValue(bars) && !OldCurve ? Math.Max(0, lv) : Math.Sqrt(Math.Max(0, lv))))); // (OnRender's bar height for a 16 x 12 pill eq)
            EventHandler rec = (s, e) =>
            {
                double now = clock.Elapsed.TotalMilliseconds;
                if (last >= 0) gaps.Add(now - last);
                last = now;
                px.Add(shown.Select(height).ToArray()); bands.Add((float[])Spectrum.Bands.Clone());
            };
            frames.Tick += rec;
            var me = System.Diagnostics.Process.GetCurrentProcess();
            TimeSpan cpu0 = me.TotalProcessorTime; var wall = System.Diagnostics.Stopwatch.StartNew();
            Pump(secs * 1000);
            me.Refresh(); double cpu = (me.TotalProcessorTime - cpu0).TotalMilliseconds / wall.Elapsed.TotalMilliseconds * 100;
            frames.Tick -= rec;
            host.Content = null; host.Close(); Pump(300);
            if (gaps.Count < 10) return "FAIL eq probe: " + gaps.Count + " ticks";
            var sorted = gaps.OrderBy(g => g).ToList();
            var lines = new List<string> {
                string.Format("ticks {0} in {1} s: every {2:F1} ms (p95 {3:F1}, max {4:F1}); CPU {5:F2}% of one core (whole probe process)", gaps.Count, secs, gaps.Average(), sorted[(int)(sorted.Count * 0.95)], sorted.Last(), cpu / Environment.ProcessorCount * Environment.ProcessorCount) };
            for (int i = 0; i < 4; i++)
            {
                var h = px.Select(v => v[i]).ToList();
                double moved = 0; for (int k = 1; k < h.Count; k++) moved += Math.Abs(h[k] - h[k - 1]);
                double mean = h.Average(), sd = Math.Sqrt(h.Select(v => (v - mean) * (v - mean)).Average());
                var hs = h.OrderBy(v => v).ToList();
                lines.Add(string.Format("bar {0}: drawn {1:F1}..{2:F1} px (10-90%: {3:F1}..{4:F1}), mean {5:F1}, sd {6:F2} px; moves {7:F1} px/s", i, hs[0], hs.Last(), hs[hs.Count / 10], hs[hs.Count * 9 / 10], mean, sd, moved / secs));
            }
            for (int b = 0; b < Spectrum.Count; b += 3)
            {
                var v = bands.Select(x => (double)x[b]).ToList(); double mean = v.Average(), sd = Math.Sqrt(v.Select(x => (x - mean) * (x - mean)).Average());
                lines.Add(string.Format("band {0}: mean {1:F2}, sd {2:F2}", b, mean, sd));
            }
            return string.Join("\n", lines);
        }

        static IEnumerable<T> Find<T>(DependencyObject root) where T : DependencyObject
        {
            for (int i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
            {
                var c = VisualTreeHelper.GetChild(root, i);
                if (c is T) yield return (T)c;
                foreach (var d in Find<T>(c)) yield return d;
            }
        }

        // NowBar.Resize after a live Regular <-> Compact switch: the pill, bubble, rings, layers and stack take the new height
        public static string ResizeCheck()
        {
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            FieldInfo style = typeof(MenuBar).GetField("testStyle", Any), compact = typeof(MenuBar).GetField("compact", Any);
            object was = compact.GetValue(null);
            try
            {
                style.SetValue(null, "islands"); compact.SetValue(null, false);
                var bar = new NowBar(); bar.Islands = true;
                var nb = typeof(NowBar);
                Func<string, FrameworkElement> f = n => (FrameworkElement)nb.GetField(n, Any).GetValue(bar);
                var bad = new List<string>();
                foreach (bool c in new[] { true, false })
                {
                    compact.SetValue(null, c);
                    bar.Resize();
                    double h = MenuBar.PillTall, inner = h - 2 * (h >= 26 ? 4 : 3);
                    var layers = (Border[])nb.GetField("layers", Any).GetValue(bar);
                    Action<string, double, double> want = (n, got, w) => { if (Math.Abs(got - w) > 0.01) bad.Add(n + " " + got + " (want " + w + ") at " + h); };
                    want("pill", f("pill").Height, h); want("mini", f("mini").Width, h); want("miniArt", f("miniArt").Width, inner); want("miniRing", f("miniRing").Width, inner);
                    want("dlRing", f("dlRing").Width, Math.Min(17, inner)); want("stack", f("stack").Height, h + 3); want("cover", f("cover").Width, inner);
                    foreach (var l in layers) { want("layer", l.Height, h); want("layer sliver", ((RectangleGeometry)l.Clip).Rect.Top, h - 1.5); }
                    want("corner", ((Border)f("pill")).CornerRadius.TopLeft, h / 2);
                }
                return bad.Count == 0 ? "PASS now bar resize (Regular <-> Compact: pill, bubble, rings, layers, stack, cover)" : "FAIL now bar resize: " + string.Join("; ", bad);
            }
            finally { style.SetValue(null, null); compact.SetValue(null, was); }
        }

        // NowCard.GlassOutline against the shader's own distance (Liquid.cs sdBox): every point of the outline on the glass's edge
        public static string OutlineCheck()
        {
            bool was = Theme.IPhone;
            try
            {
                double worst = 0; string at = "";
                foreach (bool iphone in new[] { true, false })
                    foreach (var r in new[] { new Rect(0, 0, 360, 420), new Rect(5, 3, 120, 40) })
                    {
                        Theme.IPhone = iphone;
                        double radius = 26, hx = r.Width / 2, hy = r.Height / 2, rr = Math.Min(radius * (iphone ? 1.25 : 1), Math.Min(hx, hy));
                        double k = iphone ? 4 - 2 * Math.Max(0, Math.Min(1, (rr / Math.Min(hx, hy) - 0.7) / 0.3)) : 2;
                        var flat = NowCard.GlassOutline(r, radius).GetFlattenedPathGeometry(0.01, ToleranceType.Absolute);
                        foreach (var f in flat.Figures)
                            foreach (var seg in f.Segments)
                            {
                                var poly = seg as PolyLineSegment; if (poly == null) continue;
                                foreach (var pt in poly.Points)
                                {
                                    double px = Math.Abs(pt.X - r.X - hx) - hx + rr, py = Math.Abs(pt.Y - r.Y - hy) - hy + rr;
                                    double mx = Math.Max(px, 0.0001), my = Math.Max(py, 0.0001);
                                    double d = Math.Pow(Math.Pow(mx, k) + Math.Pow(my, k), 1 / k) + Math.Min(Math.Max(px, py), 0) - rr;
                                    if (Math.Abs(d) > worst) { worst = Math.Abs(d); at = (iphone ? "iphone " : "round ") + r + " at " + pt.X.ToString("0.0") + "," + pt.Y.ToString("0.0"); }
                                }
                            }
                    }
                return worst < 0.25 ? "PASS card outline matches the glass (worst " + worst.ToString("0.00") + " px)" : "FAIL card outline off the glass by " + worst.ToString("0.00") + " px (" + at + ")";
            }
            finally { Theme.IPhone = was; }
        }

        // The music card's lyric line never cut: a real TextBlock like the card's, fitted by NowCard.FitLyric, measured at the
        // card's lyric widths; long lines (about 90 characters, one long word, a whole verse) fit its 42 px room
        public static string LyricFitCheck()
        {
            var lines = new[] { "When it's time",
                "When it's time, when it's time, when it's time (time, it's time, babe), when it's time to go",
                "Supercalifragilisticexpialidociouseventhoughthesoundofitissomethingquiteatrocious",
                string.Join(" ", Enumerable.Repeat("la la la, oh oh, yeah yeah", 12)) };
            var bad = new List<string>();
            foreach (double w in new[] { 264.0 }) // (the music card: 300 wide, 18 padding a side)
                foreach (string line in lines)
                {
                    var t = new TextBlock { FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.Bold, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center };
                    string shown = NowCard.FitLyric(t, line, w);
                    t.Text = shown;
                    t.Measure(new Size(w, double.PositiveInfinity));
                    if (t.DesiredSize.Height > NowCard.LyricRoom + 0.5) bad.Add(line.Length + " chars at " + w + " px: " + t.DesiredSize.Height.ToString("0.0") + " tall at " + t.FontSize + " px");
                    if (line.Length < 20 && t.FontSize != 15) bad.Add("a short line shrank to " + t.FontSize);
                    if (shown != line && !(line.Length > 200 && shown.EndsWith("\u2026"))) bad.Add(line.Length + " chars at " + w + " px shortened");
                }
            return bad.Count == 0 ? "PASS card lyric fits (short 15 px; 90 chars, one long word, a 300-char verse at the card's 264 px: never taller than " + NowCard.LyricRoom + " px)" : "FAIL card lyric: " + string.Join("; ", bad);
        }

        // The mock's song: a pink-to-violet cover, its colours, and the equaliser held at the mock's heights
        static void Song()
        {
            var px = new byte[64 * 64 * 4];
            for (int i = 0; i < px.Length; i += 4) { double k = (i / 4 % 64 + i / 256) / 126.0; px[i] = (byte)(153 + 93 * k); px[i + 1] = (byte)(72 + 20 * k); px[i + 2] = (byte)(236 - 97 * k); px[i + 3] = 255; }
            var art = BitmapSource.Create(64, 64, 96, 96, PixelFormats.Bgra32, null, px, 64 * 4); art.Freeze();
            Media.Title = "Song title"; Media.Artist = "Artist"; Media.Playing = true; Media.Art = art;
            ArtColors.Pretend = new[] { Color.FromRgb(236, 72, 153), Color.FromRgb(139, 92, 246) };
            Bars.PretendLevels = new[] { 0.5, 0.9, 0.35, 0.7 };
        }
    }
}
