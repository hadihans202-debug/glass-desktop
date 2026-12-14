using System;
using System.Collections.Generic;
using System.IO;
using System.Windows.Threading;

namespace Glass
{
    // Isolated desktop checks. Real WPF windows and tray-button events; sampled device values only.
    static class DesktopSurfacePerf
    {
        internal static void Run(string dir)
        {
            Directory.CreateDirectory(dir);
            Settings.NoSave = true;
            Settings.Set("bar_tray", "always");
            var results = new List<string>();
            MenuBar.Current = new MenuBar();
            MenuBar.Current.Show();
            Action captureHud = () =>
            {
                results.Add(Hud.PlacementCheck());
                var island = NowBar.Current;
                if (island == null) { results.Add("FAIL HUD: the island was not created"); return; }
                for (int kind = 0; kind < 4; kind++)
                {
                    Hud.SetPlacement(kind, 1);
                    Hud.PerfPop(kind, 2 / 3.0, kind == 3);
                    bool inIsland = island.HudAlertActive && !Hud.PerfFloating;
                    Hud.SetPlacement(kind, 2);
                    Hud.PerfPop(kind, 2 / 3.0, kind == 3);
                    bool floating = !island.HudAlertActive && Hud.PerfFloating;
                    results.Add((inIsland && floating ? "PASS" : "FAIL") + " HUD " + new[] { "volume", "brightness", "keyboard", "mic" }[kind] + " explicit island and floating popup");
                }
                Hud.SetPlacement(0, 0);
                Hud.PerfPop(0, .5, false);
                bool single = island.HudAlertActive && !Hud.PerfFloating;
                Hud.PerfPop(0, .6, false);
                bool repeat = !island.HudAlertActive && Hud.PerfFloating;
                Countdown.Start(TimeSpan.FromMinutes(5));
                Hud.SetPlacement(1, 0);
                Hud.PerfPop(1, .5, false);
                bool occupied = Countdown.Running && !island.HudAlertActive && Hud.PerfFloating;
                Countdown.Cancel();
                results.Add((single && repeat && occupied ? "PASS" : "FAIL")
                    + " HUD auto: single=" + single + ", repeated=" + repeat + ", preserves active timer=" + occupied);
            };
            Action finish = () =>
            {
                try { captureHud(); }
                catch (Exception ex) { results.Add("FAIL HUD: " + ex); }
                finally
                {
                    File.WriteAllLines(Path.Combine(dir, "desktop-surfaces.txt"), results);
                    App.Wpf.Shutdown();
                }
            };
            Action<bool, Action> tray = (motion, next) => MenuBar.Current.CheckTrayAnimation(report =>
            {
                results.Add(report);
                // Let the real dismissal finish and the same-button guard expire before reopening it.
                var settle = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(550) };
                settle.Tick += (s, e) => { settle.Stop(); next(); };
                settle.Start();
            }, motion, (width, popup) => ControlCenter.PerfPicture(
                Path.Combine(dir, "tray-" + width + (motion ? "-animated" : "-reduced") + ".png"), popup));
            App.Wpf.Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle,
                new Action(() => tray(true, () => tray(false, finish))));
            App.Wpf.Run();
        }
    }
}
