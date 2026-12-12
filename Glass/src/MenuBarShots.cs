// The menu bar's test pictures, made off screen for comparing looks and choices (not part of the running bar).
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using System.Windows.Media.Animation;

namespace Glass
{
    // The menu bar's test pictures (Glass.exe --desktop "barshots|<folder>"), kept apart from the bar itself
    public partial class MenuBar
    {
        bool pictureWash, pictureLong;
        static bool picturing;
        static readonly List<string> insetFails = new List<string>();
        // ---- Pictures of the real bar, made off screen (Glass.exe --desktop "barshots|<folder>"): the default look and mixed
        // choices, each over a plain wallpaper (and an app window below, when "maximised"). The bar is made here, never shown;
        // the choices are set in this copy's own settings and put back after
        public static string BarShots(string dir)
        {
            System.IO.Directory.CreateDirectory(dir);
            Settings.NoSave = true; // (every choice below is set and put back in memory: glass-settings.txt is never written)
            var keys = new[] { "bar_style", "bar_maximised", "bar_left", "bar_clock", "bar_size", "bar_sound", "bar_cc", "bar_tray", "bar_colour", "bar_ampm", "bar_logo",
                "bar_icon_wifi", "bar_icon_bt", "bar_icon_sound", "bar_icon_cc", "bar_icon_focus", "bar_app_icon", "bar_battery_style", "bar_battery_pct_at", "bar_battery_text", "bar_battery_low",
                "bar_weekday", "bar_day", "bar_month", "bar_year", "bar_24h", "bar_date_first", "clock_seconds", "bar_spacing", "bar_charge_anim", "bar_island_look", "bar_light_follow", "island_song_colour", "island_song_details", "island_song_icon", "bar_status" };
            var saved = keys.ToDictionary(k => k, k => Settings.Get(k, null));
            var shots = new List<Tuple<string, bool, string[]>>
            {
                Tuple.Create("1-default", false, new[] { "art=1" }),
                Tuple.Create("2-default-maximised", true, new[] { "art=1" }),
                Tuple.Create("3-islands-melt-maximised", true, new[] { "bar_maximised=melt" }),
                Tuple.Create("4-automatic-maximised", true, new[] { "bar_style=auto" }),
                Tuple.Create("5-automatic-desktop", false, new[] { "bar_style=auto" }),
                Tuple.Create("6-fullbar-compact-name-day", false, new[] { "bar_style=full", "bar_size=compact", "bar_left=name", "bar_clock=day" }),
                Tuple.Create("7-minimal", false, new[] { "bar_style=minimal" }),
                Tuple.Create("8-islands-compact-time-volume-cc-tray", false, new[] { "bar_size=compact", "bar_clock=time", "bar_sound=1", "bar_cc=1", "bar_tray=always" }),
                Tuple.Create("9-fullbar-maximised-ampm-logo", true, new[] { "bar_style=full", "bar_ampm=1", "bar_logo=1" }),
                Tuple.Create("10-islands-glasscolour", false, new[] { "bar_colour=glass" }),
                Tuple.Create("11-wifibars-btbadge-pctinside-24h-longday", false, new[] { "bar_icon_wifi=bars", "bar_icon_bt=badge", "bar_battery_pct_at=inside", "bar_24h=1", "bar_weekday=long", "bar_month=off", "bar_day=0" }),
                Tuple.Create("12-slim-ccgrid-timefirst-year-colouricon", false, new[] { "bar_battery_style=slim", "bar_icon_cc=grid", "bar_cc=1", "bar_year=1", "bar_date_first=0", "bar_month=long", "bar_app_icon=colour" }),
                Tuple.Create("13-solid-soundbars-battery27", false, new[] { "bar_battery_style=solid", "bar_sound=1", "bar_icon_sound=bars", "pct=27" }),
                Tuple.Create("14-outline-battery12-seconds", false, new[] { "bar_battery_style=outline", "pct=12", "clock_seconds=1" }),
                Tuple.Create("15-battery-100", false, new[] { "pct=100" }), Tuple.Create("16-battery-80", false, new[] { "pct=80" }), Tuple.Create("17-battery-60", false, new[] { "pct=60" }),
                Tuple.Create("18-battery-40", false, new[] { "pct=40" }), Tuple.Create("19-battery-20", false, new[] { "pct=20" }), Tuple.Create("20-battery-10", false, new[] { "pct=10" }),
                Tuple.Create("21-battery-charging-55", false, new[] { "pct=55+" }), Tuple.Create("22-battery-plugged-full", false, new[] { "pct=100+" }),
                Tuple.Create("25-look-light", false, new[] { "bar_island_look=light" }), Tuple.Create("26-look-outlined", false, new[] { "bar_island_look=outlined" }),
                Tuple.Create("27-look-bubbles", false, new[] { "bar_island_look=bubbles" }), Tuple.Create("28-look-bare", false, new[] { "bar_island_look=bare" }), Tuple.Create("29-look-album", false, new[] { "bar_island_look=album", "art=1" }),
                Tuple.Create("30-song-note-no-cover", false, new[] { "nocolours=1" }), Tuple.Create("34-song-eq-only", false, new[] { "island_song_icon=eq", "art=1" }), Tuple.Create("35-song-compact-maximised", true, new[] { "bar_size=compact", "art=1" }), Tuple.Create("36-song-note-only", false, new[] { "island_song_icon=note", "art=1" }),
                Tuple.Create("37-status-one-button-hover", false, new[] { "bar_status=one", "art=1", "wash=1" }), Tuple.Create("38-status-separate-cc-hover-wifi", false, new[] { "bar_status=separate", "art=1", "wash=1" }), Tuple.Create("39-status-one-button-rest", false, new[] { "bar_status=one", "art=1" }), Tuple.Create("40-status-one-button-light", false, new[] { "bar_status=one", "art=1", "bar_island_look=light" }),
                Tuple.Create("41-one-button-compact", false, new[] { "bar_status=one", "art=1", "bar_size=compact" }), Tuple.Create("42-tight-compact-maximised", true, new[] { "bar_spacing=tight", "bar_size=compact", "art=1" }),
                Tuple.Create("43-long-app-name-and-menus", false, new[] { "long=1", "art=1" }), Tuple.Create("44-separate-compact-bubbles", false, new[] { "bar_status=separate", "bar_size=compact", "bar_island_look=bubbles", "art=1" }), Tuple.Create("31-song-equaliser-light", false, new[] { "bar_island_look=light", "art=1" }),
                Tuple.Create("32-song-charcoal", false, new[] { "island_song_colour=charcoal", "art=1" }), Tuple.Create("33-song-full-details", false, new[] { "island_song_details=full", "art=1" }),
                Tuple.Create("23-spacing-tight-maximised", true, new[] { "bar_spacing=tight" }), Tuple.Create("24-spacing-float-maximised", true, new[] { "bar_spacing=float" }),
            };
            var made = new List<string>();
            MenuBar b;
            if (App.Wpf == null) App.Wpf = Application.Current ?? new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown }; // (the helper has no app of its own: the bar's parts start timers on it)
            try { b = Current ?? new MenuBar(); }
            catch (Exception e) { return "the bar couldn't be made here: " + e; } // (shown in barshots.txt: a diagnostic for the pictures)
            try
            {
                b.Picture(System.IO.Path.Combine(dir, "warm-up.png"), false); // (animations only start ticking after a first render: the first picture caught them half way)
                System.IO.File.Delete(System.IO.Path.Combine(dir, "warm-up.png"));
                foreach (var shot in shots)
                {
                    Put(keys, saved);
                    bool wash = false;
                    b.pretendPct = null; b.pretendPlugged = false; Media.Art = null;
                    ArtColors.Pretend = new[] { Color.FromRgb(236, 72, 153), Color.FromRgb(139, 92, 246) }; // (the mock song's cover colours: pink, violet)
                    foreach (string kv in shot.Item3) { int eq = kv.IndexOf('='); if (kv == "wash=1") wash = true; else if (kv == "long=1") { } // (a hover, still: the group's wash, or Wi-Fi's own)
                        else if (kv == "nocolours=1") ArtColors.Pretend = null; // (no cover colours: the green note)
                        else if (kv == "art=1") { var px = new byte[64 * 64 * 4]; for (int i = 0; i < px.Length; i += 4) { int x = i / 4 % 64, y = i / 256; double k = (x + y) / 126.0; px[i] = (byte)(153 + (246 - 153) * k); px[i + 1] = (byte)(72 + (92 - 72) * k); px[i + 2] = (byte)(236 + (139 - 236) * k); px[i + 3] = 255; } Media.Art = System.Windows.Media.Imaging.BitmapSource.Create(64, 64, 96, 96, PixelFormats.Bgra32, null, px, 256); } // (a pink-to-violet cover: the same colours as ArtColors.Pretend)
                        else if (kv.StartsWith("pct=")) { b.pretendPlugged = kv.EndsWith("+"); b.pretendPct = int.Parse(kv.Substring(4).TrimEnd('+')); } else Settings.Set(kv.Substring(0, eq), kv.Substring(eq + 1)); }
                    b.pictureWash = wash; b.pictureLong = shot.Item3.Contains("long=1");
                    made.Add(b.Picture(System.IO.Path.Combine(dir, shot.Item1 + ".png"), shot.Item2));
                }
            }
            catch (Exception e) { made.Add("failed: " + e); }
            finally { picturing = false; Put(keys, saved); Settings.NoSave = false; ArtColors.Pretend = null; Bars.PretendLevels = null; Media.Pretend = false; }
            made.Add((insetFails.Count == 0 ? "PASS" : "FAIL") + " bar insets: every text and glyph clear of its pill (4 px, compact 3; ends 10; washes 3) in " + shots.Count + " pictures (tightest: " + Tightest.ToString("0.##") + " px, " + TightestWhat + ")" + (insetFails.Count == 0 ? "" : ": " + insetFails.Count + " found"));
            return string.Join(Environment.NewLine, made);
        }

        static void Put(string[] keys, Dictionary<string, string> saved) { foreach (string k in keys) if (saved[k] == null) Settings.Clear(k); else Settings.Set(k, saved[k]); }

        string Picture(string file, bool maximised)
        {
            picturing = true;
            Options();
            if (wifi.Child == null) wifi.Child = BarIcons.Wifi(4); // (the status read comes later, off the UI thread)
            if (sound.Child == null) ShowSound(0.7); // (the volume read comes later too)
            string claude = System.Diagnostics.Process.GetProcessesByName("claude").Select(pr => Native.ProcessPath(pr.Id)).FirstOrDefault(x => x != null); // (the app's own icon, from its process)
            SetApp(pictureLong ? "Microsoft Visual Studio Code - Insiders Preview Edition" : "Claude", claude != null ? Glass.Icons.Get(claude, 32) : null);
            FillAppMenus((pictureLong ? new[] { "File", "Edit", "Selection", "View", "Go", "Run", "Terminal", "Window", "Help", "Extensions and Marketplace Settings", "Accounts", "Debug Console" } : new[] { "File", "Window", "Help" })
                .Select(t => new AppMenus.Menu { Title = t, Open = () => { } }).ToList());
            menuTitles.BeginAnimation(OpacityProperty, null); // (their fade-in would still be at 0 in the picture)
            FitMenus();
            Media.Title = "Love Me Harder"; Media.Artist = "Ariana Grande"; Media.Playing = true;
            Media.Pretend = true; // (the mock's song; this helper's own copy)
            Bars.PretendLevels = new[] { 0.5, 0.9, 0.35, 0.7 }; // (no sound off screen: the equaliser's bars held at these heights)
            nowBar.Update();
            btConnected = btKnown = true; BtRestyle();
            string style = Style;
            Plate(PlateFor(style, Settings.Get("bar_maximised", "stay") == "melt", maximised, false), false);
            Collapse(style == "minimal", false);
            // (nothing ticks animations in a window that isn't shown: every look straight to where it ends)
            plate.BeginAnimation(OpacityProperty, null); plate.Opacity = plateWant ? 1 : 0;
            IslandFill.BeginAnimation(Brush.OpacityProperty, null); IslandFill.Opacity = plateWant ? 0 : 1;
            Fill.BeginAnimation(SolidColorBrush.ColorProperty, null);
            lift.BeginAnimation(TranslateTransform.YProperty, null); lift.Y = collapsedNow ? -(BarHeight + 2) : 0;
            stage.BeginAnimation(OpacityProperty, null); stage.Opacity = collapsedNow ? 0 : 1;
            stage.Visibility = Visibility.Visible;
            pill.BeginAnimation(OpacityProperty, null); pill.Opacity = collapsedNow ? 1 : 0; pill.Visibility = collapsedNow ? Visibility.Visible : Visibility.Collapsed;
            menuTitles.BeginAnimation(OpacityProperty, null); menuTitles.Opacity = 1;
            if (trayIsland != null) { trayIsland.BeginAnimation(OpacityProperty, null); trayIsland.Opacity = 1; }
            pillClock.Text = clock.Text;
            var wait = new DispatcherFrame(); var pause = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(900) }; // (the pills' grow-ins end)
            pause.Tick += (s, e) => { pause.Stop(); wait.Continue = false; }; pause.Start(); Dispatcher.PushFrame(wait);
            nowBar.SettleForPicture(); // (its fade-in and grow-in hadn't begun ticking off screen: settled, pictures only)
            var root = (FrameworkElement)Content;
            double w = SystemParameters.PrimaryScreenWidth, scale = 2, below = 44;
            root.Width = w; root.Height = BarHeight;
            root.Measure(new Size(w, BarHeight));
            root.Arrange(new Rect(0, 0, w, BarHeight));
            if (pictureWash) { Color c = Theme.BarInk.Color; ApplyStatus(); c.A = (byte)(255 * (StatusMode == "one" ? 0.14 + GroupRest : 0.14)); if (StatusMode == "one") groupWash.Color = c; else items["wifi"].Background = new SolidColorBrush(c); } // (a hover, held for the picture)
            root.UpdateLayout();
            var barPic = new System.Windows.Media.Imaging.RenderTargetBitmap((int)(w * scale), (int)(BarHeight * scale), 96 * scale, 96 * scale, PixelFormats.Pbgra32);
            barPic.Render(root);
            var dv = new DrawingVisual();
            using (DrawingContext dc = dv.RenderOpen())
            {
                var paper = new LinearGradientBrush(Color.FromRgb(46, 78, 150), Color.FromRgb(150, 86, 160), new Point(0, 0), new Point(1, 1));
                dc.DrawRectangle(paper, null, new Rect(0, 0, w, BarHeight + below));
                if (maximised) dc.DrawRectangle(new SolidColorBrush(Color.FromRgb(32, 33, 36)), null, new Rect(0, reserved > 0 || ReserveWanted(Style) ? BarHeight : 0, w, BarHeight + below)); // (an app window, maximised under the bar)
                dc.DrawImage(barPic, new Rect(0, 0, w, BarHeight));
            }
            var pic = new System.Windows.Media.Imaging.RenderTargetBitmap((int)(w * scale), (int)((BarHeight + below) * scale), 96 * scale, 96 * scale, PixelFormats.Pbgra32);
            pic.Render(dv);
            var png = new System.Windows.Media.Imaging.PngBitmapEncoder();
            png.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(pic));
            using (var f = System.IO.File.Create(file)) png.Save(f);
            file += "  (menus " + menuTitles.Children.Count + ", shown " + menuTitles.Children.OfType<UIElement>().Count(m => m.Visibility == Visibility.Visible) + ", opacity " + menuTitles.Opacity + ")";
            var inset = InsetFails(System.IO.Path.GetFileNameWithoutExtension(file));
            insetFails.AddRange(inset);
            return file + "  (music: has " + Media.Has + ", capsule " + nowBar.Capsule.Visibility + " " + nowBar.Capsule.Opacity.ToString("0.00") + " " + nowBar.Capsule.ActualWidth.ToString("0") + ", middle " + (middleIsland == null ? "none" : middleIsland.Visibility + " " + middleIsland.ActualWidth.ToString("0")) + ")" + (inset.Count == 0 ? ", insets OK" : ", INSETS: " + string.Join(" | ", inset));
        }
    }
}
