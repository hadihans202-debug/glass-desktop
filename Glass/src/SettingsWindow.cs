// Glass Settings: one glass window like macOS System Settings, sections on the left, their settings on the right.
// Every control calls the same code the menus call (App.Apply, Appearance, GlassWindow.SetTint, MenuBar.PinTray,
// Focus.Mode...), so a switch here does exactly what the menu item did and nothing new is saved.
// It stays open when it loses focus (a prompt or menu it opens takes the focus); Esc or the red dot closes it.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public partial class SettingsWindow : GlassWindow
    {
        // Sections built in from a part kept out of this repo (where it exists): added to the sidebar, filled below
        partial void MoreSections(System.Collections.Generic.List<string[]> list);
        partial void FillMore(string section);
        partial void MoreRows(string section, StackPanel side); // rows under a section's own row in the sidebar
        partial void MoreTitle(ref string title);
        static SettingsWindow current;
        static string last = "General";
        // name, glyph, tile colour (white glyphs on coloured tiles read on dark and light glass alike)
        static readonly string[][] Sections =
        {
            new[] { "General", "", "#8E8E93" }, new[] { "Menu Bar", "", "#0A84FF" }, new[] { "Dock", "", "#5E5CE6" },
            new[] { "Widgets", "", "#30B0C7" }, new[] { "Desktop", "\uE7F4", "#64D2FF" }, new[] { "Notifications", "", "#FF3B30" }, new[] { "Focus", "", "#5856D6" },
            new[] { "Calendar", "", "#FF9500" }, new[] { "Battery & Power", "", "#34C759" }, new[] { "About", "", "#8E8E93" },
        };
        readonly StackPanel side = new StackPanel(), pane = new StackPanel { Margin = new Thickness(26, 16, 26, 20) };
        bool closing, confirmIslands;

        // section: a sidebar name or its start ("dock", "battery"); null = the one shown last
        public static void Open(string section = null)
        {
            if (section != null) last = Sections.Select(s => s[0]).FirstOrDefault(n => n.StartsWith(section, StringComparison.OrdinalIgnoreCase)) ?? last;
            if (current == null || current.closing) { var w = new SettingsWindow(); w.Closed += (s, e) => { if (current == w) current = null; }; current = w; w.Show(); } // (one still fading out is left to close)
            current.confirmIslands = false;
            current.Build();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero); // Alt tap: Windows lets Glass take the foreground from a menu click
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(current.Handle);
            current.Activate();
        }

        SettingsWindow()
        {
            Radius = 18;
            Milk = -0.4; // as dark as the Games window: small text stays readable over busy apps
            Soften = 12;
            const double w = 780, h = 540;
            GlassWidth = w;
            Height = h + 2 * Shadow;
            Root.Height = h;
            Left = (SystemParameters.PrimaryScreenWidth - Width) / 2;
            Top = (SystemParameters.PrimaryScreenHeight - Height) / 2;

            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(214) });
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            // Sidebar: a shade darker, rounded on the left only so it follows the glass's corners
            var bar = new DockPanel();
            var lights = new StackPanel { Orientation = Orientation.Horizontal, Height = 46, Margin = new Thickness(18, 0, 0, 0), Background = Brushes.Transparent };
            var red = new Ellipse { Width = 12, Height = 12, Fill = Tile("#FF5F57"), Cursor = Cursors.Hand, ToolTip = "Close" };
            red.MouseLeftButtonUp += (s, e) => Dismiss();
            lights.Children.Add(red);
            for (int i = 0; i < 2; i++) lights.Children.Add(new Ellipse { Width = 12, Height = 12, Fill = Theme.FillHover2, Margin = new Thickness(8, 0, 0, 0) }); // (no minimize / zoom here)
            lights.MouseLeftButtonDown += (s, e) => { if (e.Source == lights) DragMove(); };
            DockPanel.SetDock(lights, System.Windows.Controls.Dock.Top);
            bar.Children.Add(lights);
            bar.Children.Add(Theme.Rubber(new ScrollViewer { Content = side, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly })); // (scrolls when it's taller than the window)
            grid.Children.Add(new Border { Background = Theme.Fill, CornerRadius = new CornerRadius(Radius, 0, 0, Radius), Child = bar });
            var scroll = Theme.Rubber(new ScrollViewer { Content = pane, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly });
            // The wheel scrolls the page, even over a slider or a text box (a slider took it: scrolling past one changed it)
            scroll.PreviewMouseWheel += (s, e) =>
            {
                for (var d = e.OriginalSource as DependencyObject; d != null && d != scroll; d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d))
                    if (d is PillSlider || d is TextBox) { scroll.ScrollToVerticalOffset(scroll.VerticalOffset - e.Delta * 0.4); e.Handled = true; return; }
            };
            Grid.SetColumn(scroll, 1);
            grid.Children.Add(scroll);
            Root.Children.Add(grid);

            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { Dismiss(); e.Handled = true; } };
            Activated += (s, e) => Build(); // back from a prompt or Control Center: show what's true now
            LocationChanged += (s, e) => QueueBackdrop(); // dragged: read the glass at its new spot
            Loaded += (s, e) => SpringIn(0.95);
        }

        void Dismiss()
        {
            if (closing) return;
            closing = true;
            SpringOut(0.97, Close);
        }

        void Build()
        {
            side.Children.Clear();
            var all = Sections.ToList();
            MoreSections(all);
            foreach (string[] s in all) { side.Children.Add(SideRow(s)); MoreRows(s[0], side); }
            pane.Children.Clear();
            string heading = last;
            MoreTitle(ref heading);
            var title = Dropdown.Text(heading, 20, Theme.Primary, true);
            title.FontFamily = Theme.Display;
            title.Margin = new Thickness(2, 6, 0, 16);
            title.Background = Brushes.Transparent;
            title.MouseLeftButtonDown += (s, e) => DragMove();
            pane.Children.Add(title);
            try { Fill(); } catch (Exception e) { Log.Write(e); }
        }

        FrameworkElement SideRow(string[] s)
        {
            var dp = new DockPanel();
            var tile = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(6), Background = Tile(s[2]), Margin = new Thickness(0, 0, 10, 0), Child = Dropdown.Glyph(s[1], 12, Brushes.White) };
            dp.Children.Add(tile);
            dp.Children.Add(Dropdown.Text(s[0], 13, Theme.Primary, false));
            var b = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(6, 5, 8, 5), Margin = new Thickness(10, 1, 10, 1), Child = dp, Cursor = Cursors.Hand };
            if (s[0] == last) b.Background = Theme.Selected; else Theme.Hover(b, Brushes.Transparent);
            b.MouseLeftButtonUp += (o, e) => { last = s[0]; confirmIslands = false; Build(); };
            return b;
        }

        // ---------------------------------------------------------- the sections

        void Fill()
        {
            switch (last)
            {
                case "General":
                    string[] looks = { "dark", "light", "auto" };
                    Group(Row("Appearance", "Auto: light from sunrise to sunset at your weather city", Chips(new[] { "Dark", "Light", "Auto" }, Array.IndexOf(looks, Appearance.Mode), i => Appearance.Set(looks[i]), 210)),
                        Row("Glass", "Clear to tinted, for every glass surface", TintSlider()),
                        Row("Reduce transparency", "Solid panels instead of see-through glass; lighter on the GPU", Opt("solid_glass", false)),
                        Row("Glass highlights", "A soft light follows the mouse over glass", Toggle("highlights")),
                        Row("iPhone style", "Smoother corners, buttons that press in, volume and alerts in the island, coloured cards, banners out of the island", Switch(Settings.On("iphone", false), on => App.Apply("iphone", on))),
                        Row("Reduce motion", "No bounces or springs: things slide and fade", Opt("reduce_motion", false)));
                    Group(Row("Keyboard light", "G-Helper puts its own level back on plug / unplug and wake", Chips(new[] { "Off", "Low", "Med", "High" }, KeyboardLight.Level, KeyboardLight.Set, 230)));
                    Header("Keyboard Shortcuts", "Off: the keys go to the app in front, as without Glass");
                    Group(Row("Spotlight", "Alt+Space", Opt("key_spotlight", true)),
                        Row("Apps", "Alt+F1 (also NVIDIA's screenshot key)", Opt("key_apps", true)),
                        Row("Mission Control", "Ctrl+Up", Opt("key_mission", true)));
                    Group(Row("Volume click", "A soft click when the volume changes", Opt("volume_click", false)),
                        Row("Spotlight web results", "\"Search the web\" at the end of Spotlight's results", Opt("spotlight_web", true)));
                    break;

                case "Menu Bar":
                    bool islands = Settings.On("islands", false);
                    Group(Row("Menu bar", null, Toggle("menubar")),
                        Row("Music bars move with the sound", "Off: Glass stops listening to the sound and the bars stay still", Switch(Spectrum.Allowed, on => { Settings.Set("music_bars_sound", on ? "1" : "0"); Spectrum.Check(); })),
                        Row("Islands", "The bar splits into floating glass islands. Glass restarts to apply it.", Switch(islands, on => confirmIslands = true)),
                        Row("Hide the menu bar automatically", "It slides away and comes back when the mouse touches the top edge", Opt("bar_autohide", false)),
                        Row("App menus", "File, Edit, View... of the app in front, listed when you click its name", Opt("app_menus", true)));
                    if (confirmIslands)
                        Group(Row("Restart Glass now to turn islands " + (islands ? "off" : "on") + "?", "Open apps stay open; Glass is back in a few seconds",
                            Buttons(Button("Cancel", () => confirmIslands = false), Button("Restart", () => { Settings.Set("islands", islands ? "0" : "1"); App.Restart(); }))));
                    Header("Clock and Status", null);
                    Group(Row("Show seconds", null, Opt("clock_seconds", false)),
                        Row("Show the date", null, Opt("clock_date", true)),
                        Row("Battery percentage", null, Opt("battery_pct", true)),
                        Row("Weather", Settings.Get("weather_city", "").Length > 0 ? "Temperature next to the date" : "Set a weather city first (Widgets)", Opt("bar_weather", false)));
                    Header("Shown in the Bar", null);
                    Group(Row("Spotlight search", null, Opt("bar_search", true)),
                        Row("Mic and camera dots", "Orange / green while an app uses the mic or camera", Opt("privacy_dots", true)),
                        Row("Sound", null, Opt("bar_sound", true)),
                        Row("Battery", null, Opt("bar_battery", true)),
                        Row("Bluetooth", null, Opt("bar_bt", true)),
                        Row("Wi-Fi", null, Opt("bar_wifi", true)),
                        Row("Control Center", null, Opt("bar_cc", true)),
                        Row(Friday.Name, "Your assistant (not set up yet)", Opt("bar_friday", true)));
                    Header("Live Activities", "What the Now Bar shows");
                    Group(new[] { new[] { "music", "Music" }, new[] { "timer", "Timers and stopwatch" }, new[] { "call", "Calls" }, new[] { "download", "Downloads and copies" },
                                  new[] { "charging", "Charging and low battery" }, new[] { "calendar", "Next meeting" }, new[] { "game", "Game sessions" },
                                  new[] { "earbuds", "Earbuds and Bluetooth" }, new[] { "rain", "Rain coming" }, new[] { "scores", "Live scores" }, new[] { "vpn", "VPN and hotspot" } }
                        .Select(k => Row(k[1], null, Opt("live_" + k[0], true))).Concat(new[] { Row("Lyrics", "Synced lyrics in the music card", Opt("lyrics", true)) }).ToArray());
                    Header("Menu Bar Icons", "Switched on: always shown in the bar, not under the › arrow");
                    var icons = TrayService.Shown.Where(t => !string.IsNullOrEmpty(t.Exe)).GroupBy(t => t.Exe, StringComparer.OrdinalIgnoreCase).OrderBy(g => System.IO.Path.GetFileNameWithoutExtension(g.Key))
                        .Select(g => { string exe = g.Key; bool on = MenuBar.TrayPins.Contains(System.IO.Path.GetFileName(exe)); return Row(AppName(exe), null, Switch(on, v => MenuBar.PinTray(exe, v))); }).ToArray();
                    if (icons.Length > 0) Group(icons); else Note("No apps have menu bar icons right now.");
                    break;

                case "Dock":
                    Group(Row("Dock", null, Toggle("dock")),
                        Row("Magnification", "Icons grow under the mouse", Toggle("magnify")),
                        Row("Minimize windows into the dock", null, Toggle("minimize_fx")),
                        Row("Hide Windows taskbar", "Only while the dock and the menu bar are both on", Toggle("hide_taskbar")));
                    double[] sizes = { 40, 48, 58, 68 };
                    string[] sides = { "bottom", "left", "right" };
                    Group(Row("Size", null, Chips(new[] { "Small", "Medium", "Large", "Huge" }, Array.IndexOf(sizes, Settings.Num("dock_size", 48)), i => { Settings.Set("dock_size", sizes[i]); if (App.Dock != null) App.Dock.Reload(); }, 260)),
                        Row("Position on screen", null, Chips(new[] { "Bottom", "Left", "Right" }, Array.IndexOf(sides, Settings.Get("dock_position", "bottom")), i => { Settings.Set("dock_position", sides[i]); if (App.Dock != null) App.Dock.Reload(); }, 230)));
                    break;

                case "Desktop":
                    Header("Hot Corners", "Hold the mouse in a corner of the screen");
                    Group(new[] { new[] { "tl", "Top left" }, new[] { "tr", "Top right" }, new[] { "bl", "Bottom left" }, new[] { "br", "Bottom right" } }
                        .Select(c => Wide(c[1], null, Chips(ShowDesktop.ActNames, Array.IndexOf(ShowDesktop.Acts, ShowDesktop.Action(c[0])), i => Settings.Set("corner_" + c[0], ShowDesktop.Acts[i]), double.NaN))).ToArray());
                    Group(Row("Click wallpaper to show the desktop", "Windows move aside, like macOS", Opt("wallpaper_click", true)),
                        Row("Screenshot thumbnail", "A small preview bottom right after a screenshot", Opt("screenshot_thumb", true)),
                        Row("Dim widgets", "Widgets fade while an app is in front", Opt("dim_widgets", false)),
                        Row("Screen time", "Counts time per app for the Screen Time widget", Opt("screen_time", true)));
                    break;

                case "Widgets":
                    string city = Settings.Get("weather_city", "");
                    Group(Row("Desktop widgets", null, Toggle("widgets")),
                        Row("Widgets on the desktop", "Add, remove and resize them", Button("Edit Widgets…", WidgetGallery.Open)));
                    Group(Row("Weather city", city.Length > 0 ? city + " (also sets sunrise / sunset for Auto appearance)" : "Not set", Button("Change…", Weather.AskCity)));
                    break;

                case "Notifications":
                    Group(Row("Do Not Disturb", "No banners; notifications wait in Notification Center", Switch(Notify.Dnd, on => Glass.Focus.Mode = on ? "dnd" : "")), // (through Focus, as Notification Center does: a Focus timer is cleared)
                        Row("Preview", "Shows a sample banner", Button("Show", Notify.Sample)));
                    double[] secs = { 4, 6, 10 };
                    string[] previews = { "always", "never" };
                    Group(Row("Banners stay for", null, Chips(new[] { "4 s", "6 s", "10 s" }, Array.IndexOf(secs, Settings.Num("banner_secs", 6)), i => Settings.Set("banner_secs", secs[i]), 200)),
                        Row("Show message text", "Off: only the app's name, the message waits in Notification Center", Chips(new[] { "Show", "Hide" }, Array.IndexOf(previews, Settings.Get("notify_preview", "always")), i => Settings.Set("notify_preview", previews[i]), 160)));
                    Group(Row("Which apps can notify you", "Set per app in Windows", Button("Windows Settings…", () => Catalog.Open("ms-settings:notifications"))));
                    break;

                case "Focus":
                    string[] modes = { "", "dnd", "work", "gaming", "sleep" };
                    string mode = Glass.Focus.Mode;
                    DateTime? until = Glass.Focus.Until;
                    Group(Wide("Focus", mode != "" && until != null ? "On until " + until.Value.ToString("t", System.Globalization.CultureInfo.CurrentCulture) : "Work, Gaming and Sleep let through banners from the apps you pick",
                        Chips(modes.Select(Glass.Focus.Name).ToArray(), Array.IndexOf(modes, mode), i => Glass.Focus.Mode = modes[i], double.NaN)));
                    Group(Row("Allowed apps and timers", "In the Focus menu", Button("Open Focus…", Glass.Focus.Open)));
                    Note("Blocked notifications wait in Notification Center.");
                    break;

                case "Calendar":
                    var urls = Calendar.Urls;
                    Group(Row("Google Calendar", urls.Count == 0 ? "Not connected. Your next meeting shows in the Now Bar and the calendar widget." : urls.Count + " connected (read only)",
                        Button(urls.Count == 0 ? "Connect…" : "Add…", Calendar.Ask)));
                    // shortcut: Calendar.Fetch is private, so a removed calendar's events go at its next 5-minute read; make Fetch public if that matters
                    if (urls.Count > 0) Group(urls.Select((u, i) => Row("Calendar " + (i + 1), Host(u), Button("Remove", () => Settings.Set("calendar_ics", string.Join(" ", Calendar.Urls.Where(x => x != u)))))).ToArray());
                    Header("Add Events", "Click a day in the menu bar calendar to add an event; it goes into your Google Calendar (and your phone)");
                    Group(Row("Google sign-in", GoogleCalendar.Ready ? "Connected" : gcalStatus ?? "Needs a free Google \"Desktop app\" key once (Google Cloud Console)",
                        GoogleCalendar.Ready ? Button("Disconnect", () => { GoogleCalendar.Disconnect(); gcalStatus = null; Build(); }) : GoogleCalendar.HasKey ? Buttons(Button("New key…", () => { Settings.Set("gcal_client_id", ""); ConnectGoogle(); }), Button("Connect…", ConnectGoogle)) : Button("Connect…", ConnectGoogle)));
                    break;

                case "Battery & Power":
                    Group(Row("Auto appearance only when plugged in", "On battery Auto stays dark: light lights far more of the OLED", Switch(!Appearance.OnBattery, on => Appearance.SetOnBattery(!on))));
                    Group(Wide("Keep awake", "No sleep and the screen stays on", Chips(new[] { "Off", "1 hour", "While plugged in", "Always" }, Toggles.Awake, Toggles.SetAwake, double.NaN)));
                    break;

                case "About":
                    string self = Process.GetCurrentProcess().MainModule.FileName, log = System.IO.Path.Combine(Settings.Dir, "glass-errors.log");
                    Group(Row("Glass", "A macOS-style desktop for Windows", null),
                        Row("Build", File.GetLastWriteTime(self).ToString("f", System.Globalization.CultureInfo.CurrentCulture), null),
                        Row("Location", Settings.Dir, null),
                        Row("Error log", File.Exists(log) ? (new FileInfo(log).Length / 1024 + 1) + " KB" : "Nothing logged", File.Exists(log) ? Button("Open", () => Catalog.Open(log)) : null));
                    if (File.Exists(log)) Group(Row("Clear the error log", null, Button("Clear", () => { try { File.WriteAllText(log, ""); } catch (Exception ex) { Log.Write(ex); } })));
                    Group(Row("Settings folder", "Glass's settings and logs", Button("Open", () => Catalog.Open(Settings.Dir))));
                    if (Updater.Waiting) Group(Row("A new version is waiting", "It goes in by itself while you're away; now restarts Glass", Button("Install now", Updater.InstallNow)));
                    Group(Row("Start Glass when you sign in", null, Switch(Settings.On("autostart", true), AutoStart)),
                        Row("Restart Glass", "Open apps stay open; Glass is back in a few seconds", Button("Restart", App.Restart)),
                        Row("Quit Glass", "Windows' own taskbar and banners come back", Button("Quit", App.Quit)));
                    break;

                default: FillMore(last); break;
            }
        }

        static string AppName(string exe)
        {
            string name = null;
            try { name = FileVersionInfo.GetVersionInfo(exe).FileDescription; } catch { }
            return string.IsNullOrWhiteSpace(name) ? System.IO.Path.GetFileNameWithoutExtension(exe) : name;
        }

        // The calendar links are secret: only their site is shown
        static string Host(string url) { try { return new Uri(url).Host; } catch { return "link"; } }

        // ---------------------------------------------------------- pieces

        static Brush Tile(string hex) { var b = new SolidColorBrush((Color)ColorConverter.ConvertFromString(hex)); b.Freeze(); return b; }

        // Runs a change, then redraws the pane so it shows the new state (like a menu's Rebuild)
        void Do(Action a) { try { a(); } catch (Exception e) { Log.Write(e); } Build(); }

        Border Toggle(string key) { return Switch(Settings.On(key, true), on => App.Apply(key, on)); }
        // Two prompts (the key's id, then its secret), then Google's sign-in in the browser
        static string gcalStatus;
        void ConnectGoogle()
        {
            if (GoogleCalendar.HasKey) { SignInGoogle(null, null); return; } // (signed out or expired: the saved key is used again)
            new TextPrompt("Google key: Client ID", "Google Cloud Console > APIs & Services > Credentials > your \"Desktop app\" OAuth client. Paste its Client ID. Esc cancels.", id =>
            {
                id = id.Trim();
                if (id.Length == 0) return;
                new TextPrompt("Google key: Client secret", "Paste the same client's Client secret. Then sign in with Google in the browser that opens.", secret =>
                {
                    secret = secret.Trim();
                    if (secret.Length > 0) SignInGoogle(id, secret);
                }).Show();
            }).Show();
        }

        void SignInGoogle(string id, string secret)
        {
            gcalStatus = "Waiting for the Google sign-in in your browser…";
            if (IsLoaded) Build();
            Action<string> done = err => { gcalStatus = err; if (IsLoaded) Build(); };
            if (id == null) GoogleCalendar.Connect(done); else GoogleCalendar.Connect(id, secret, done);
        }

        Border Opt(string key, bool def) { return Switch(Settings.On(key, def), on => App.Apply(key, on)); } // (App.Apply saves it, then acts on the keys it knows)

        // The "Glass Desktop" sign-in task, switched on or off (schtasks, in the background: it takes a moment)
        static void AutoStart(bool on)
        {
            Settings.Set("autostart", on ? "1" : "0");
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    using (var p = Process.Start(new ProcessStartInfo("schtasks.exe", "/Change /TN \"Glass Desktop\" /" + (on ? "ENABLE" : "DISABLE")) { CreateNoWindow = true, UseShellExecute = false }))
                        if (!p.WaitForExit(10000) || p.ExitCode != 0) Log.Write("sign-in task: schtasks didn't finish");
                }
                catch (Exception e) { Log.Write(e); }
            });
        }

        // macOS switch: accent blue when on
        Border Switch(bool on, Action<bool> set)
        {
            var knob = new Ellipse { Width = 18, Height = 18, Fill = Brushes.White, Margin = new Thickness(2), HorizontalAlignment = on ? HorizontalAlignment.Right : HorizontalAlignment.Left };
            var b = new Border { Width = 38, Height = 22, CornerRadius = new CornerRadius(11), Background = on ? Theme.Accent : Theme.FillHover2, Child = knob, Cursor = Cursors.Hand };
            b.MouseLeftButtonUp += (s, e) => Do(() => set(!on));
            return b;
        }

        // Segmented control; width NaN = the row's full width
        FrameworkElement Chips(string[] names, int on, Action<int> pick, double width)
        {
            var row = new UniformGrid { Rows = 1 };
            for (int i = 0; i < names.Length; i++)
            {
                int k = i;
                var chip = new Border { Height = 26, Margin = new Thickness(2), CornerRadius = new CornerRadius(7), Cursor = Cursors.Hand, Child = Dropdown.Text(names[i], 12.5, Theme.Primary, i == on) };
                ((TextBlock)chip.Child).HorizontalAlignment = HorizontalAlignment.Center;
                if (i == on) chip.Background = Theme.FillHover2; else Theme.Hover(chip, Brushes.Transparent);
                chip.MouseLeftButtonUp += (s, e) => Do(() => pick(k));
                row.Children.Add(chip);
            }
            return new Border { Width = width, CornerRadius = new CornerRadius(9), Background = Theme.Fill, Padding = new Thickness(1), Child = row };
        }

        Border Button(string text, Action run)
        {
            var b = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(12, 4, 12, 5), Background = Theme.FillHover, Cursor = Cursors.Hand, Child = Dropdown.Text(text, 12.5, Theme.Primary, false) };
            b.MouseEnter += (s, e) => b.Background = Theme.FillHover2;
            b.MouseLeave += (s, e) => b.Background = Theme.FillHover;
            b.MouseLeftButtonUp += (s, e) => Do(run);
            return b;
        }

        static FrameworkElement Buttons(params FrameworkElement[] list)
        {
            var p = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var b in list) { b.Margin = new Thickness(6, 0, 0, 0); p.Children.Add(b); }
            return p;
        }

        PillSlider TintSlider()
        {
            var tint = new PillSlider("") { Width = 210 };
            tint.Set(GlassWindow.Tint, false);
            tint.Changed = GlassWindow.SetTint; // live while you drag, saved once it rests (as in Control Center)
            return tint;
        }

        // Title (and grey caption) on the left, a control on the right
        static FrameworkElement Row(string title, string caption, FrameworkElement right)
        {
            var dp = new DockPanel { Margin = new Thickness(14, 9, 12, 9), MinHeight = 26 };
            if (right != null)
            {
                right.VerticalAlignment = VerticalAlignment.Center;
                right.Margin = new Thickness(16, 0, 0, 0);
                DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
                dp.Children.Add(right);
            }
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(title, 13, Theme.Primary, false));
            if (caption != null)
            {
                var c = Dropdown.Text(caption, 11.5, Theme.Secondary, false);
                c.TextWrapping = TextWrapping.Wrap;
                c.Margin = new Thickness(0, 1, 0, 0);
                text.Children.Add(c);
            }
            dp.Children.Add(text);
            return dp;
        }

        // Title row with a full-width control under it (chips too wide for the right side)
        static FrameworkElement Wide(string title, string caption, FrameworkElement control)
        {
            var s = new StackPanel();
            s.Children.Add(Row(title, caption, null));
            control.Margin = new Thickness(12, 0, 12, 12);
            s.Children.Add(control);
            return s;
        }

        // macOS's grouped rows: a rounded card, thin lines between rows
        void Group(params FrameworkElement[] rows)
        {
            var stack = new StackPanel();
            for (int i = 0; i < rows.Length; i++)
            {
                if (i > 0) stack.Children.Add(new Rectangle { Height = 1, Fill = Theme.Fill, Margin = new Thickness(14, 0, 0, 0) });
                stack.Children.Add(rows[i]);
            }
            pane.Children.Add(new Border { CornerRadius = new CornerRadius(10), Background = Theme.Fill, Margin = new Thickness(0, 0, 0, 14), Child = stack });
        }

        void Header(string title, string caption)
        {
            var t = Dropdown.Text(title, 13, Theme.Primary, true);
            t.Margin = new Thickness(4, 6, 0, 0);
            pane.Children.Add(t);
            if (caption != null) Note(caption);
        }

        void Note(string text)
        {
            var t = Dropdown.Text(text, 11.5, Theme.Secondary, false);
            t.TextWrapping = TextWrapping.Wrap;
            t.Margin = new Thickness(4, 2, 0, 8);
            pane.Children.Add(t);
        }
    }
}
