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
                Privacy.MicApps = new List<string>(); Privacy.CamApps = new List<string>(); Put(null, nb, "milliwatts", 0);
                bar.Update(); Pump(500);
            };
            var scenes = new List<KeyValuePair<string, Action>>
            {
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
                    done.Add(sc.Key);
                }
                catch (Exception e) { done.Add(sc.Key + " FAILED " + e.GetType().Name + ": " + e.Message); }
            }
            // the split: one, two (a bubble), four (+2 on the bubble), and the bubbles fanned out
            try
            {
                reset();
                callApp = "Discord"; callSince = DateTime.UtcNow.AddMinutes(-3); keepCall();
                bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-1.png"), wall, 420, 90);
                Countdown.Start(TimeSpan.FromMinutes(9));
                keepCall(); bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-2.png"), wall, 420, 90);
                Downloads.List.Add(new Downloads.Item { Key = "a", Name = "a.zip", Source = "x", Done = 1, Total = 4, Speed = 1000000 });
                Put(bar, nb, "copiedText", "Copied  \u00B7  Image"); Put(bar, nb, "copiedUntil", DateTime.UtcNow.AddMinutes(5));
                keepCall(); bar.Update(); Pump(900); keepCall(); bar.Update(); Pump(800); keepCall(); bar.Update(); Pump(100); Save(bar.Capsule, Path.Combine(dir, "split-3-plus.png"), wall, 420, 90);
                keepCall(); bar.Update(); nb.GetMethod("Fan", Any).Invoke(bar, new object[] { true }); Pump(900);
                Save(bar.Capsule, Path.Combine(dir, "split-4-fanned.png"), wall, 420, 90);
                nb.GetMethod("Fan", Any).Invoke(bar, new object[] { false });
                done.Add("split");
            }
            catch (Exception e) { done.Add("split FAILED " + e.GetType().Name + ": " + e.Message); }
            // expanded: each card's content on a dark plate (the real card's frosted glass needs the screen behind it)
            foreach (string kind in new[] { "call", "timer", "recording", "download", "stopwatch", "calendar", "battery", "charging", "bluetooth", "game" })
            {
                try
                {
                    reset();
                    switch (kind)
                    {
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
                    Save(new Border { Background = plate, CornerRadius = new CornerRadius(22), Padding = new Thickness(4), Child = content }, Path.Combine(dir, "expanded-" + kind + ".png"), wall, 420, 300);
                    card.Close();
                    done.Add("expanded " + kind);
                }
                catch (Exception e) { done.Add("expanded " + kind + " FAILED " + e.GetType().Name + ": " + e.Message); }
            }
            File.Delete(Path.Combine(dir, "compact-warmup.png"));
            reset();
            Media.Pretend = false;
            return string.Join("\n", done);
        }

        static KeyValuePair<string, Action> Scene(string name, Action a) { return new KeyValuePair<string, Action>(name, a); }
    }
}
