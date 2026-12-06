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
    public class SettingsWindow : GlassWindow
    {
        static SettingsWindow current;
        static string last = "General";
        // name, glyph, tile colour (white glyphs on coloured tiles read on dark and light glass alike)
        static readonly string[][] Sections =
        {
            new[] { "General", "", "#8E8E93" }, new[] { "Menu Bar", "", "#0A84FF" }, new[] { "Dock", "", "#5E5CE6" },
            new[] { "Widgets", "", "#30B0C7" }, new[] { "Notifications", "", "#FF3B30" }, new[] { "Focus", "", "#5856D6" },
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
            bar.Children.Add(side);
            grid.Children.Add(new Border { Background = Theme.Fill, CornerRadius = new CornerRadius(Radius, 0, 0, Radius), Child = bar });
            var scroll = Theme.Rubber(new ScrollViewer { Content = pane, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly });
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
            foreach (string[] s in Sections) side.Children.Add(SideRow(s));
            pane.Children.Clear();
            var title = Dropdown.Text(last, 20, Theme.Primary, true);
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
                        Row("Glass highlights", "A soft light follows the mouse over glass", Toggle("highlights")),
                        Row("iPhone style", "Smoother corners, buttons that press in, volume and alerts in the island, coloured cards, banners out of the island", Switch(Settings.On("iphone", false), on => App.Apply("iphone", on))));
                    Group(Row("Keyboard light", "G-Helper puts its own level back on plug / unplug and wake", Chips(new[] { "Off", "Low", "Med", "High" }, KeyboardLight.Level, KeyboardLight.Set, 230)));
                    break;

                case "Menu Bar":
                    bool islands = Settings.On("islands", false);
                    Group(Row("Menu bar", null, Toggle("menubar")),
                        Row("Music bars move with the sound", "Off: Glass stops listening to the sound and the bars stay still", Switch(Spectrum.Allowed, on => { Settings.Set("music_bars_sound", on ? "1" : "0"); Spectrum.Check(); })),
                        Row("Islands", "The bar splits into floating glass islands. Glass restarts to apply it.", Switch(islands, on => confirmIslands = true)));
                    if (confirmIslands)
                        Group(Row("Restart Glass now to turn islands " + (islands ? "off" : "on") + "?", "Open apps stay open; Glass is back in a few seconds",
                            Buttons(Button("Cancel", () => confirmIslands = false), Button("Restart", () => { Settings.Set("islands", islands ? "0" : "1"); App.Restart(); }))));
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
                    Group(Row("Quit Glass", "Windows' own taskbar and banners come back", Button("Quit", App.Quit)));
                    break;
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
            Note(caption);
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
