// --shot <dir>: starts the dock and widgets (widgets on top so they can be seen over other windows),
// opens Spotlight and the Apps grid, and saves screenshots for checking the look. Changes nothing.
using System;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Threading;

namespace Glass
{
    public static class Shots
    {
        public static void Run(string dir, bool clickOnly = false)
        {
            Directory.CreateDirectory(dir);
            IntPtr foregroundBeforeTest = Native.GetForegroundWindow();
            Widgets.OnTop = true;
            Catalog.LoadAsync(App.Wpf.Dispatcher);
            Events.Start();
            Media.Start();
            Lyrics.Start();
            TrayService.Start(); // real tray icons for the menu bar (Explorer keeps getting them too)
            Notify.Peek();
            MenuBar.Current = new MenuBar();
            MenuBar.Current.Show();
            App.Dock = new Dock();
            App.Dock.Start();
            App.Widgets = new Widgets();
            App.Widgets.Start();
            var desktopProbe = new Window
            {
                Title = "Glass desktop click check", Width = 180, Height = 85, ShowInTaskbar = false,
                Left = SystemParameters.PrimaryScreenWidth - 205, Top = SystemParameters.PrimaryScreenHeight - 175
            };
            desktopProbe.Show();
            desktopProbe.Activate();
            var steps = new Action[]
            {
                () => { TrayService.Feed(0, MenuBar.Current.Handle); Save(dir, "desktop.png"); File.WriteAllLines(Path.Combine(dir, "apps.txt"), Catalog.Apps.Select(a => (a.Tool ? "TOOL " : "APP  ") + a.Name + "  |  " + a.Id + "  |  " + a.Exe)); },
                () => { previewed = App.Dock.PreviewForShot(); },
                () => Save(dir, "dock-previews.png"),
                () => { Previews.CloseAll(); MenuBar.Current.CheckTrayAnimation(result => trayAnimation = result); },
                () => {
                    try { ClickCheck(dir, foregroundBeforeTest); }
                    finally {
                        desktopProbe.Close();
                        if (clickOnly) { TrayService.Stop(); App.Wpf.Shutdown(); }
                    }
                },
                () => { App.Dock.MouseAt(App.Dock.LayerCenterForShot()); },
                () => Save(dir, "dock-magnified.png"),
                () => { App.Dock.MouseGone(); App.Spotlight.Toggle(); },
                () => { App.Spotlight.TypeForShot("chr"); },
                () => Save(dir, "spotlight.png"),
                () => { App.Spotlight.TypeForShot("5 km to mi"); },
                () => Save(dir, "spotlight-units.png"),
                () => { App.Spotlight.TypeForShot("blue"); },
                () => Save(dir, "spotlight-settings.png"),
                () => App.Spotlight.MenuForShot(),
                () => Save(dir, "spotlight-menu.png"),
                () => { App.Spotlight.Toggle(); },
                () => { App.Launchpad.Toggle(); },
                () => Save(dir, "apps.png"),
                () => { App.Launchpad.Toggle(); GamesWindow.OpenForShot(); },
                () => Save(dir, "games.png"),
                () => { GamesWindow.Toggle(); MissionControl.Toggle(); },
                () => Save(dir, "mission-control.png"),
                () => { MissionControl.Toggle(); App.Dock.StackForShot(); },
                () => Save(dir, "downloads.png"),
                () => { Stack.CloseForShot(); Countdown.Start(TimeSpan.FromMinutes(5)); Hud.ShowForShot(); },
                () => Save(dir, "hud-and-timer.png"),
                () => Focus.Open(),
                () => Save(dir, "focus.png"),
                () => WidgetGallery.Open(),
                () => Save(dir, "widget-gallery.png"),
                () => { Dropdown.CloseAll(); ScreenTime.Start(); foreach (Widgets.Kind k in Widgets.Kinds().Where(k => !k.On)) App.Widgets.Set(k, true); },
                () => { },
                () => Save(dir, "new-widgets.png"),
                () => { foreach (Widgets.Kind k in Widgets.Kinds().Where(k => !k.On)) App.Widgets.Set(k, false); Countdown.Cancel(); },
                () => { Dropdown.CloseAll(); Countdown.Start(TimeSpan.FromMinutes(25)); },
                () => Save(dir, "nowbar-collapsed.png"),
                () => { NowBar.Current.OpenForShot("timer"); Later(140, () => Save(dir, "nowbar-morph.png")); },
                () => Save(dir, "nowbar-timer.png"),
                () => { if (Media.Has) NowBar.Current.OpenForShot("music"); },
                () => { },
                () => Save(dir, "nowbar-music.png"),
                () => Countdown.Cancel(),
                () => { foreach (Window w in App.Wpf.Windows.OfType<NowCard>().ToList()) w.Close(); Theme.SetLight(true); GlassWindow.SetTint(GlassWindow.Tint); ControlCenter.Toggle(); },
                () => Save(dir, "light-control-center.png"),
                () => { Dropdown.CloseAll(); Theme.SetLight(false); GlassWindow.SetTint(GlassWindow.Tint); },
                () => Notify.Sample(),
                () => Save(dir, "banner.png"),
                () => MenuBar.Current.Open("nc"),
                () => Save(dir, "notification-center.png"),
                () => { Dropdown.CloseAll(); ControlCenter.Toggle(); },
                () => Save(dir, "control-center.png"),
                () => { ControlCenter.Toggle(); if (MenuBar.Current.OpenMore != null) MenuBar.Current.OpenMore(); },
                () => Save(dir, "tray-more.png"),
                () => MenuBar.Current.Open("wifi"),
                () => { },
                () => Save(dir, "menu-wifi.png"), // after the scan (a few seconds)
                () => MenuBar.Current.Open("battery"),
                () => Save(dir, "menu-battery.png"),
                () => MenuBar.Current.Open("sound"),
                () => Save(dir, "menu-sound.png"),
                () => MenuBar.Current.Open("bt"),
                () => Save(dir, "menu-bluetooth.png"),
                () => Dropdown.CloseAll(),
                () => LogoMenu.Open(),
                () => Save(dir, "logo-menu.png"),
                () => { File.WriteAllLines(Path.Combine(dir, "tray.txt"), TrayService.Icons.Select(i => i.Pid + "  " + (i.Hidden ? "hidden " : "") + (i.Image == null ? "no-image " : "") + "v" + i.Version + "  " + i.Tip.Replace("\n", " "))); },
                () => { TrayService.Stop(); App.Wpf.Shutdown(); },
            };
            int n = 0;
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2.5) };
            t.Tick += (s, e) =>
            {
                try { steps[n](); } catch (Exception ex) { Log.Write(ex); }
                n++;
                if (n >= steps.Length) t.Stop();
            };
            t.Start();
            App.Wpf.Run();
        }

        static bool previewed;
        static string trayAnimation = "FAIL tray animation did not finish";
        static void Later(int ms, Action a) { var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) }; t.Tick += (s, e) => { t.Stop(); a(); }; t.Start(); }

        // Self-check for the click-blocking bug: clear parts of the screen must belong to other apps, not Glass
        static void ClickCheck(string dir, IntPtr foregroundBeforeTest)
        {
            var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            double dpi = App.SystemDpi, bar = MenuBar.BarHeight;
            var points = new[]
            {
                new { Name = "on the menu bar logo", X = (int)(25 * dpi), Y = (int)(bar / 2 * dpi), Ours = true },
                new { Name = "the menu bar between its pills", X = MenuBar.Current.ClearBarX(), Y = (int)(bar / 2 * dpi), Ours = MenuBar.Current.BarGapHasPlate }, // (Automatic can show the full plate over a maximised app)
                new { Name = "just under the menu bar", X = b.Width / 2, Y = (int)((bar + 12) * dpi), Ours = false },
                new { Name = "screen centre", X = b.Width / 2, Y = b.Height / 2, Ours = false },
                new { Name = "left middle", X = b.Width / 5, Y = b.Height * 3 / 5, Ours = false },
                new { Name = "beside the dock", X = b.Width / 20, Y = b.Height - (int)(30 * dpi), Ours = false },
                new { Name = "open space above the dock", X = b.Width / 2, Y = b.Height - (int)((Dock.PillHeight + 50) * dpi), Ours = false },
                new { Name = "inside the clock widget", X = (int)(80 * dpi), Y = (int)((80 + bar) * dpi), Ours = true },
                new { Name = "where the window previews were (closed)", X = previewed ? Previews.LastCenter.X : b.Width / 2, Y = previewed ? Previews.LastCenter.Y : b.Height / 2, Ours = false },
            };
            int me = Native.Pid;
            var lines = new System.Collections.Generic.List<string>();
            bool pass = true;
            foreach (var pt in points)
            {
                IntPtr h = Native.WindowFromPoint(new POINT { X = pt.X, Y = pt.Y });
                int pid; Native.GetWindowThreadProcessId(h, out pid);
                bool ours = pid == me;
                // a desktop widget you placed there is meant to be clicked (the "left middle" spot fell on Desktop Stacks)
                var src = ours && !pt.Ours ? System.Windows.Interop.HwndSource.FromHwnd(h) : null;
                bool widget = src != null && src.RootVisual is WidgetWindow;
                if (ours != pt.Ours && !widget) pass = false;
                lines.Add((ours == pt.Ours || widget ? "PASS " : "FAIL ") + pt.Name + ": " + (widget ? "Glass widget" : ours ? "Glass" : Native.ClassOf(h)));
            }
            // The probe and the tray can take focus. Glass windows deliberately never count as
            // covering the Dock, so check an actual external app rather than our new foreground.
            bool offScreen = Dock.Covered(new RECT { Left = -9000, Top = -9000, Right = -8000, Bottom = -8000 });
            RECT fg;
            int foregroundPid;
            Native.GetWindowThreadProcessId(foregroundBeforeTest, out foregroundPid);
            bool front = foregroundPid != me && Native.GetWindowRect(foregroundBeforeTest, out fg) && Dock.Covered(Middle(fg));
            if (!front)
                front = Widgets.AppWindows().Where(rect => b.Contains((rect.Left + rect.Right) / 2, (rect.Top + rect.Bottom) / 2))
                    .Any(rect => Dock.Covered(Middle(rect)));
            // Tray reader: the fake icon sent in the first step was read with its tip and callback message
            bool tray = TrayService.Icons.Any(i => i.Tip == TrayService.TestTip && i.Callback == 0x8063 && i.Id == 4242);
            TrayService.Feed(2, MenuBar.Current.Handle);
            lines.Add((tray ? "PASS" : "FAIL") + " tray reader: a fake 'add icon' message was read correctly");
            string pin = App.Dock.PinCheck();
            lines.Add(pin);
            foreach (string check in new[] { ShareX.Check(), Dock.OwnsCheck(), Dock.FitCheck(), Calls.Check(), TrayService.InkCheck(), MenuBar.Current != null ? MenuBar.Current.StyleCheck() : "FAIL menu bar styles: no menu bar", Photos.LocalPathCheck(), MissionControl.LayoutCheck(), Actions.Check(), RemindersWidget.ParseCheck(), Updater.SelfCheck(), Updater.SwapCheck(), Photos.Check(), Calendar.Check(), TrayService.TrimCheck(), TrayService.AnswerCheck(), Toasts.Check(), Copies.Check(), LapWatch.Check(), Scores.Check(), JumpLists.Check(), Energy.Check(), Focus.TimerCheck(), Notify.GroupCheck(), Downloads.Check(), DesktopStacksWidget.Check(), Screenshot.Check(), Watchdog.SelfCheck(), Actions.PlusCheck(), CcLayout.CheckLine(), Answers.Check(), QuickLook.Check(), TextBits.Check(), Launchpad.Check(), Photos.ProbeCheck(), ArtColors.Check(), Weather.Check(), Appearance.Check(), Lyrics.SelfCheck(), LyricSources.Check(), LyricScript.Check(), ArtColors.DarkCheck(), NowBar.SongIconCheck(), NowBar.PriorityCheck(), Spectrum.SelfCheck(), Charge.Check(), Countdown.Check(), Focus.Check(), Native.FullscreenCheck(), MenuBar.TrayLayoutCheck(), trayAnimation, Hud.MicCheck(), Notify.ReplayCheck(), Settings.RecoveryCheck(), Charge.GamingSnapshotCheck(), Widgets.StackingCheck(), Privacy.CheckUsage(), Theme.FeelCheck(), Motion.Check(), ShowDesktop.Check(), Dock.LayoutCheck2(), AppMenus.Check(), MonthMenu.Check(), GoogleCalendar.Check(), Dock.HiddenCheck(), Glass.Windows.UnderBarCheck(), GlassWindow.ReadableCheck(), GlassColours.Check(), GameLib.Check(), MenuCheck.Check(), Widgets.GapCheck(), IslandShots.ResizeCheck(), IslandShots.OutlineCheck() })
            {
                lines.Add(check);
                if (check.StartsWith("FAIL")) pass = false;
            }
            lines.Add(previewed ? "previews were shown (dock-previews.png)" : "SKIP previews: no open app window");
            string night = Toggles.NightCheck();
            lines.Add(night);
            if (night.StartsWith("FAIL")) pass = false;
            // An icon asking for a system message (WM_CLOSE) to the menu bar itself must be refused, not sent
            bool refused = !TrayService.Click(new TrayIcon { Hwnd = MenuBar.Current.Handle, Callback = 0x10, Id = 1 }, false, new POINT());
            lines.Add((refused ? "PASS" : "FAIL") + " tray safety check: a system message from an icon is refused");
            if (!refused) pass = false;
            string saver = Toggles.SaverCheck();
            lines.Add(saver);
            if (saver.StartsWith("FAIL")) pass = false;
            string banners = Notify.BannerCheck();
            lines.Add(banners);
            if (banners.StartsWith("FAIL")) pass = false;
            if (offScreen || !front || !tray || pin.StartsWith("FAIL")) pass = false;
            lines.Add((!offScreen ? "PASS" : "FAIL") + " dock cover check: empty spot is not covered");
            lines.Add((front ? "PASS" : "FAIL") + " dock cover check: an external app window covers its own middle");
            lines.Insert(0, pass ? "CLICK CHECK PASSED" : "CLICK CHECK FAILED");
            File.WriteAllLines(Path.Combine(dir, "clicks.txt"), lines);
        }

        static RECT Middle(RECT r)
        {
            int x = (r.Left + r.Right) / 2, y = (r.Top + r.Bottom) / 2;
            return new RECT { Left = x, Top = y, Right = x + 2, Bottom = y + 2 };
        }

        static void Save(string dir, string name)
        {
            var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            using (var bmp = new System.Drawing.Bitmap(b.Width, b.Height))
            {
                using (var g = System.Drawing.Graphics.FromImage(bmp)) g.CopyFromScreen(b.Left, b.Top, 0, 0, b.Size);
                using (var half = new System.Drawing.Bitmap(bmp, b.Width / 2, b.Height / 2)) half.Save(Path.Combine(dir, name));
            }
        }
    }
}
