// What's new and first run. One glass card in the middle of the screen, made once and parked off-screen between uses
// (showing it is a glass read off the UI thread and a move, never a new window); it springs in and fades out, and its
// pages swap by a crossfade and a short slide of their own pixels (the window never changes size).
// - What's new: the first start of a newer build than the one last seen: "What's new in b30", three highlights each
//   with a "Try it" / "Show me" button, "Full list" (everything in the build, scrollable) and Continue. Once per build.
// - First run (no settings file before this start): four cards, glass colour, Dock side, menu bar style, power plans;
//   each can be skipped; the last says where to change them later.
// Neither shows over a game or full screen: it waits for a calm desktop (and a moment without typing or clicking).
// Settings > About: "What's New after updates" (off: never shown) and "Show" (now).
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using Side = System.Windows.Controls.Dock; // (Glass.Dock is the Dock)

namespace Glass
{
    public static class WhatsNew
    {
        // ---------------------------------------------------------- this build (filled in at install time)

        public const string Build = "b31";

        class Light { public string Glyph, Title, Text, Button; public Color Tint; public Action Run; }

        static Light[] Highlights()
        {
            return new[]
            {
                new Light { Glyph = "", Tint = Color.FromRgb(10, 132, 255), Title = "A new menu bar", Button = "Show me",
                    Text = "Floating pills, six looks, your own icons and clock, a 5-bar battery", Run = () => SettingsWindow.Open("Menu Bar") },
                new Light { Glyph = "", Tint = Color.FromRgb(255, 159, 10), Title = "Colourful live activities", Button = "Show me",
                    Text = "Each activity glows in its own colour; two at once split into bubbles", Run = () => SettingsWindow.Open("Live Activities") },
                new Light { Glyph = "", Tint = Color.FromRgb(48, 209, 88), Title = "Your own lyrics", Button = "Set up",
                    Text = "Add a lyrics folder, script or server, synced to the song", Run = () => SettingsWindow.Open("Live Activities") },
            };
        }

        static readonly string[] New =
        {
            "Menu bar: floating pills like the mock, with Light, Outlined, Bubbles, Album and No-background looks",
            "Menu bar: choose each icon's style and every part of the date and time",
            "Song pill: album cover, title and an equaliser in the album's colours",
            "Live activities: calls with voice levels, timers, recording, downloads, charging, meetings, mic/camera, Focus, game mode",
            "Lyrics: your own folder, script or server, plus more free sources",
            "Scroll over the sound icon to change the volume",
        };

        static readonly string[] Fixes =
        {
            "Apps grid and Mission Control reopen in milliseconds and no longer pile up memory",
            "Minimize and restore follow one smooth path, mirrored",
            "F6 takes a screenshot everywhere again, Chrome included",
            "The Games key box stays open until you save",
            "Copied passwords never show on screen",
        };

        // ---------------------------------------------------------- when to show

        static DispatcherTimer wait;
        static string due;      // "new" or "setup", waiting for a calm moment
        static Card card;

        // Called once at start (DesktopMenu.Start); decides now, shows later
        public static void Start()
        {
            if (App.ShotMode) return;
            string file = Path.Combine(Settings.Dir, "glass-settings.txt");
            bool fresh;
            try { fresh = !File.Exists(file) || File.GetCreationTimeUtc(file) >= System.Diagnostics.Process.GetCurrentProcess().StartTime.ToUniversalTime(); }
            catch (Exception) { fresh = false; }
            if (fresh) Settings.Set("setup_pending", "1"); // (kept until the cards are done or skipped: a restart meanwhile shows them again)
            due = Decide(fresh, Settings.On("setup_pending", false), Settings.Get("whats_new_seen", null), Settings.On("whats_new", true));
            if (due != "new") Settings.Set("whats_new_seen", Build); // (a new install, or the card is off: nothing old to tell later)
            if (due == null) return;
            wait = new DispatcherTimer { Interval = TimeSpan.FromSeconds(8) };
            wait.Tick += (s, e) =>
            {
                wait.Interval = TimeSpan.FromSeconds(4);
                if (Glass.Focus.GameHold() != null || Glass.Focus.Fullscreen() || Native.IdleSeconds() < 2) return;
                wait.Stop();
                if (due == "new") { Settings.Set("whats_new_seen", Build); ShowNew(); }
                else ShowSetup();
            };
            wait.Start();
        }

        // "setup" (first run, or its cards not finished yet), "new" (a newer build than last seen, card on) or null
        internal static string Decide(bool fresh, bool setupPending, string seen, bool cardOn)
        {
            if (fresh || setupPending) return "setup";
            return cardOn && Number(Build) > Number(seen) ? "new" : null;
        }

        internal static int Number(string build)
        {
            int n;
            return build != null && build.Length > 1 && int.TryParse(build.Substring(1), out n) ? n : 0;
        }

        // Self-check (no window): shows once per build; never on a new install; off means off; setup comes back until done
        public static string Check()
        {
            string later = "b" + (Number(Build) + 1);
            var fails = new List<string>();
            if (Decide(false, false, "b29", true) != "new") fails.Add("an update did not show it");
            if (Decide(false, false, null, true) != "new") fails.Add("an update from a build before the card did not show it");
            if (Decide(false, false, Build, true) != null) fails.Add("it showed twice for one build");
            if (Decide(false, false, later, true) != null) fails.Add("an older build showed it");
            if (Decide(false, false, "b29", false) != null) fails.Add("it showed while switched off");
            if (Decide(true, false, null, true) != "setup") fails.Add("a new install did not get the first-run cards");
            if (Decide(false, true, Build, true) != "setup") fails.Add("unfinished first-run cards did not come back");
            if (Number("b9") >= Number("b10")) fails.Add("build numbers compared as text");
            return fails.Count == 0 ? "PASS what's new: once per build, first run on a new install, off means off"
                                    : "FAIL what's new: " + string.Join("; ", fails);
        }

        public static void ShowNew() { Ready(); card.WhatsNewPage(); }
        public static void ShowSetup() { Ready(); card.SetupPage(0); }
        static void Ready() { if (card == null) card = new Card(); }

        // ---------------------------------------------------------- the card

        class Card : GlassWindow
        {
            const double W = 460, H = 420;
            readonly Grid host = new Grid { ClipToBounds = true };
            bool up, going;

            public Card()
            {
                GpuSeeThrough = true;
                NoActivate = true;
                ShowActivated = false;
                Topmost = true;
                ShowInTaskbar = false;
                MotionArea = "menus";
                Radius = 24;
                Milk = Dropdown.Look[1];
                Highlight = Dropdown.Look[2];
                Soften = (int)Dropdown.Look[0];
                Root.Height = H;
                Root.Children.Add(host);
                GlassWidth = W;
                Height = H + 2 * Shadow;
                Left = -30000; Top = 0; // (made and drawn off every screen once; parked there between uses)
            }

            // Puts a page in: the first one as the card springs in, later ones by a crossfade and a short slide
            void Page(UIElement page)
            {
                var old = host.Children.Cast<UIElement>().ToList();
                host.Children.Add(page);
                if (!up || going)
                {
                    foreach (var o in old) host.Children.Remove(o);
                    Open();
                    return;
                }
                var move = new TranslateTransform(28, 0);
                page.RenderTransform = move;
                page.Opacity = 0;
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(28, 0, TimeSpan.FromMilliseconds(Motion.Ms("menus", 260))) { EasingFunction = ease });
                page.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(Motion.Ms("menus", 200))));
                foreach (var o in old)
                {
                    var gone = o;
                    gone.IsHitTestVisible = false;
                    var fade = new DoubleAnimation(gone.Opacity, 0, TimeSpan.FromMilliseconds(Motion.Ms("menus", 140)));
                    fade.Completed += (s, e) => host.Children.Remove(gone);
                    gone.BeginAnimation(OpacityProperty, fade);
                }
            }

            void Open()
            {
                if (!IsVisible) Show();
                up = true; going = false;
                var at = new Rect(Math.Round((SystemParameters.PrimaryScreenWidth - Width) / 2), Math.Round((SystemParameters.PrimaryScreenHeight - Height) / 2 - 30), Width, Height);
                ReadGlassFor(at, () => { if (!up) return; Left = at.X; Top = at.Y; GrowFrom = new Point(0.5, 0.5); SpringIn(0.92); });
                // A game or video going full screen later: the card steps off screen until it's over (it's topmost)
                if (watch == null)
                {
                    watch = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
                    watch.Tick += (s, e) =>
                    {
                        if (!up || going) { watch.Stop(); return; }
                        bool full = Glass.Focus.Fullscreen();
                        if (full && Left > -20000) { placed = new Point(Left, Top); Left = -30000; }
                        else if (!full && Left <= -20000 && placed.HasValue) { Left = placed.Value.X; Top = placed.Value.Y; }
                    };
                }
                placed = at.TopLeft;
                watch.Start();
            }
            DispatcherTimer watch;
            Point? placed;

            public void Close(Action then)
            {
                if (!up || going) { if (then != null) then(); return; }
                going = true;
                SpringOut(0.96, () =>
                {
                    if (!going) return;
                    going = false; up = false; Left = -30000;
                    host.Children.Clear();
                    if (then != null) then();
                });
            }

            // ------------------------------------------------------ What's new

            public void WhatsNewPage()
            {
                var lights = Highlights();
                var page = new DockPanel { Margin = new Thickness(26, 24, 26, 20), LastChildFill = true };

                var head = new StackPanel { Orientation = Orientation.Horizontal };
                head.Children.Add(Badge("", Color.FromRgb(10, 132, 255), Color.FromRgb(191, 90, 242), 52));
                var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(14, 0, 0, 0) };
                words.Children.Add(Words("What's new in " + Build, 21, FontWeights.SemiBold, Theme.Primary, Theme.Display));
                words.Children.Add(Words(lights.Length + " highlights · " + Fixes.Length + " fixes", 13, FontWeights.Normal, Theme.Secondary));
                head.Children.Add(words);
                DockPanel.SetDock(head, Side.Top);
                page.Children.Add(head);

                var foot = Footer(Link("Full list", FullListPage), Button("Continue", true, () => Close(null)));
                DockPanel.SetDock(foot, Side.Bottom);
                page.Children.Add(foot);

                var rows = new StackPanel { Margin = new Thickness(0, 18, 0, 0) };
                foreach (var h in lights)
                {
                    var light = h;
                    var row = new DockPanel { Margin = new Thickness(0, 0, 0, 14) };
                    var b = Button(light.Button, false, () => { if (light.Run != null) Close(light.Run); });
                    b.VerticalAlignment = VerticalAlignment.Center;
                    DockPanel.SetDock(b, Side.Right);
                    row.Children.Add(b);
                    var icon = Badge(light.Glyph, light.Tint, Shade(light.Tint), 36);
                    DockPanel.SetDock(icon, Side.Left);
                    row.Children.Add(icon);
                    var text = new StackPanel { Margin = new Thickness(12, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
                    text.Children.Add(Words(light.Title, 14, FontWeights.SemiBold, Theme.Primary));
                    var t = Words(light.Text, 12.5, FontWeights.Normal, Theme.Secondary);
                    t.TextWrapping = TextWrapping.Wrap;
                    text.Children.Add(t);
                    row.Children.Add(text);
                    rows.Children.Add(row);
                }
                page.Children.Add(rows);
                Page(page);
            }

            void FullListPage()
            {
                var page = new DockPanel { Margin = new Thickness(26, 22, 26, 20) };
                var head = new DockPanel();
                var back = Link("‹  Back", WhatsNewPage);
                DockPanel.SetDock(back, Side.Left);
                head.Children.Add(back);
                head.Children.Add(new TextBlock { Text = Build, FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Right });
                DockPanel.SetDock(head, Side.Top);
                page.Children.Add(head);

                var foot = Footer(null, Button("Continue", true, () => Close(null)));
                DockPanel.SetDock(foot, Side.Bottom);
                page.Children.Add(foot);

                var list = new StackPanel { Margin = new Thickness(0, 0, 8, 0) };
                Section(list, "New", New);
                Section(list, "Fixed", Fixes);
                var scroll = Theme.Smooth(new ScrollViewer { Content = list, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Margin = new Thickness(0, 12, -8, 0) });
                page.Children.Add(scroll);
                Page(page);
            }

            static void Section(StackPanel into, string title, string[] lines)
            {
                into.Children.Add(Words(title, 13, FontWeights.SemiBold, Theme.Primary).With(new Thickness(0, into.Children.Count == 0 ? 0 : 14, 0, 6)));
                foreach (string line in lines)
                {
                    var row = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                    var dot = Words("•", 13, FontWeights.Normal, Theme.Secondary);
                    dot.Width = 14;
                    DockPanel.SetDock(dot, Side.Left);
                    row.Children.Add(dot);
                    var t = Words(line, 13, FontWeights.Normal, Theme.Primary);
                    t.TextWrapping = TextWrapping.Wrap;
                    row.Children.Add(t);
                    into.Children.Add(row);
                }
            }

            // ------------------------------------------------------ First run

            static readonly string[] Steps = { "colour", "dock", "bar", "power" };

            public void SetupPage(int step)
            {
                if (step >= Steps.Length) { Settings.Set("setup_pending", "0"); Close(null); return; }
                var page = new DockPanel { Margin = new Thickness(26, 24, 26, 20) };

                var dots = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
                for (int i = 0; i < Steps.Length; i++)
                    dots.Children.Add(new Border { Width = i == step ? 18 : 6, Height = 6, CornerRadius = new CornerRadius(3), Margin = new Thickness(3, 0, 3, 0), Background = i == step ? Theme.Accent : Theme.Faint });
                DockPanel.SetDock(dots, Side.Top);
                page.Children.Add(dots);

                bool last = step == Steps.Length - 1;
                int next = step + 1;
                var foot = Footer(Link("Skip", () => SetupPage(next)), Button(last ? "Done" : "Next", true, () => SetupPage(next)));
                DockPanel.SetDock(foot, Side.Bottom);
                page.Children.Add(foot);

                var body = new StackPanel { Margin = new Thickness(0, 22, 0, 0) };
                string glyph, title, text;
                Color tint;
                FrameworkElement choice;
                switch (Steps[step])
                {
                    case "colour":
                        glyph = ""; tint = Color.FromRgb(255, 150, 40); title = "Pick a glass colour";
                        text = "Menus, the Dock and panels take it on. Match wallpaper follows your background.";
                        choice = Colours();
                        break;
                    case "dock":
                        glyph = ""; tint = Color.FromRgb(10, 132, 255); title = "Where should the Dock go?";
                        text = "It holds your apps, open windows, Downloads and the Trash.";
                        string[] sides = { "bottom", "left", "right" };
                        choice = Chips(new[] { "Bottom", "Left", "Right" }, Array.IndexOf(sides, Settings.Get("dock_position", "bottom")), i =>
                        {
                            Settings.Set("dock_position", sides[i]);
                            if (App.Dock != null) App.Dock.Reload();
                        });
                        break;
                    case "bar":
                        glyph = ""; tint = Color.FromRgb(191, 90, 242); title = "Menu bar style";
                        text = "Islands float in pieces; Automatic becomes a full bar when an app is maximised; Minimal is a clock until the mouse touches the top. More in Settings > Menu Bar.";
                        string[] styles = { "islands", "auto", "full", "minimal" };
                        int now = Array.IndexOf(styles, MenuBar.Style);
                        choice = Chips(new[] { "Islands", "Automatic", "Full bar", "Minimal" }, now < 0 ? 0 : now, i => { Settings.Set("bar_style", styles[i]); if (MenuBar.Current != null) MenuBar.Current.Options(); });
                        if (Settings.Get("bar_style", null) == null) Settings.Set("bar_style", "islands");
                        break;
                    default:
                        glyph = ""; tint = Color.FromRgb(48, 209, 88); title = "Power plans";
                        text = "ModePicker switches G-Helper's modes (Silent, Balanced, Turbo) and their GPU, from its tray icon.";
                        choice = Button("Open ModePicker", false, OpenModePicker);
                        choice.HorizontalAlignment = HorizontalAlignment.Left;
                        break;
                }
                body.Children.Add(Badge(glyph, tint, Shade(tint), 52));
                body.Children.Add(Words(title, 21, FontWeights.SemiBold, Theme.Primary, Theme.Display).With(new Thickness(0, 14, 0, 4)));
                var t = Words(text, 13, FontWeights.Normal, Theme.Secondary);
                t.TextWrapping = TextWrapping.Wrap;
                body.Children.Add(t);
                choice.Margin = new Thickness(0, 18, 0, 0);
                body.Children.Add(choice);
                if (last)
                {
                    var later = Words("You can change all of these later in Glass Settings: Appearance, Dock, Menu Bar, and Battery and Power.", 12.5, FontWeights.Normal, Theme.Secondary);
                    later.TextWrapping = TextWrapping.Wrap;
                    later.Margin = new Thickness(0, 22, 0, 0);
                    body.Children.Add(later);
                }
                page.Children.Add(body);
                Page(page);
            }

            // Swatches: Default plus every fixed colour, and Match wallpaper; picking one tints the glass at once
            FrameworkElement Colours()
            {
                var panel = new StackPanel();
                var wrap = new WrapPanel();
                var name = Words("", 12.5, FontWeights.Normal, Theme.Secondary).With(new Thickness(2, 8, 0, 0));
                var rings = new List<Border>();
                var choices = GlassColours.All.Where(c => c.Swatch != null || c.Key == "default" || c.Key == "wallpaper").ToList();
                Action mark = () =>
                {
                    string mode = GlassColours.Mode;
                    for (int i = 0; i < choices.Count; i++) rings[i].BorderBrush = choices[i].Key == mode ? Theme.Accent : Brushes.Transparent;
                    var c = choices.FirstOrDefault(x => x.Key == mode);
                    name.Text = c != null ? c.Name : "";
                };
                foreach (var c in choices)
                {
                    var choice = c;
                    Brush fill = c.Swatch.HasValue ? (Brush)new SolidColorBrush(c.Swatch.Value)
                        : c.Key == "wallpaper" ? new LinearGradientBrush(Color.FromRgb(255, 150, 40), Color.FromRgb(10, 132, 255), 45)
                        : new LinearGradientBrush(Color.FromArgb(90, 255, 255, 255), Color.FromArgb(40, 255, 255, 255), 90);
                    var dot = new Border { Width = 24, Height = 24, CornerRadius = new CornerRadius(12), Background = fill, BorderBrush = Theme.Faint, BorderThickness = new Thickness(1) };
                    var ring = new Border { Width = 32, Height = 32, CornerRadius = new CornerRadius(16), BorderThickness = new Thickness(2), Child = dot, Margin = new Thickness(0, 0, 6, 6), Background = Brushes.Transparent, Cursor = System.Windows.Input.Cursors.Hand, ToolTip = c.Name };
                    ring.MouseLeftButtonUp += (s, e) => { GlassColours.Set(choice.Key); mark(); };
                    rings.Add(ring);
                    wrap.Children.Add(ring);
                }
                mark();
                panel.Children.Add(wrap);
                panel.Children.Add(name);
                return panel;
            }

            // A row of choices, the picked one filled
            static FrameworkElement Chips(string[] names, int picked, Action<int> pick)
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal };
                var chips = new List<Border>();
                Action<int> mark = n =>
                {
                    for (int i = 0; i < chips.Count; i++)
                    {
                        chips[i].Background = i == n ? Theme.Accent : Theme.Faint;
                        ((TextBlock)chips[i].Child).Foreground = i == n ? Brushes.White : Theme.Primary;
                    }
                };
                for (int i = 0; i < names.Length; i++)
                {
                    int n = i;
                    var chip = new Border { Child = Words(names[i], 13, FontWeights.SemiBold, Theme.Primary), Padding = new Thickness(14, 7, 14, 8), Margin = new Thickness(0, 0, 6, 0), CornerRadius = new CornerRadius(16), Cursor = System.Windows.Input.Cursors.Hand };
                    chip.MouseLeftButtonUp += (s, e) => { mark(n); pick(n); };
                    chips.Add(chip);
                    row.Children.Add(chip);
                }
                mark(picked);
                return row;
            }

            // ModePicker's own panel, as a click on its tray icon would open it (a second ModePicker.exe just exits)
            static void OpenModePicker()
            {
                var icon = TrayService.Icons.FirstOrDefault(i => i.Exe != null && Path.GetFileName(i.Exe).Equals("ModePicker.exe", StringComparison.OrdinalIgnoreCase));
                if (icon == null) { Confirmations.Show("modepicker", "", 1, n => "ModePicker isn't running", null); return; }
                POINT p;
                Native.GetCursorPos(out p);
                TrayService.Click(icon, false, p);
            }

            // ------------------------------------------------------ pieces

            static FrameworkElement Footer(FrameworkElement left, FrameworkElement right)
            {
                var foot = new DockPanel { Margin = new Thickness(0, 14, 0, 0), LastChildFill = false };
                if (right != null) { DockPanel.SetDock(right, Side.Right); foot.Children.Add(right); }
                if (left != null) { DockPanel.SetDock(left, Side.Left); left.VerticalAlignment = VerticalAlignment.Center; foot.Children.Add(left); }
                return foot;
            }

            static Border Button(string text, bool primary, Action run)
            {
                var b = new Border
                {
                    Child = Words(text, 13, FontWeights.SemiBold, primary ? Brushes.White : Theme.Accent),
                    Padding = new Thickness(primary ? 20 : 14, 6, primary ? 20 : 14, 7),
                    CornerRadius = new CornerRadius(15),
                    Background = primary ? Theme.Accent : Theme.Faint,
                    Cursor = System.Windows.Input.Cursors.Hand,
                };
                b.MouseEnter += (s, e) => b.Opacity = 0.85;
                b.MouseLeave += (s, e) => b.Opacity = 1;
                b.MouseLeftButtonUp += (s, e) => { e.Handled = true; run(); };
                return b;
            }

            static FrameworkElement Link(string text, Action run)
            {
                var t = Words(text, 13, FontWeights.Normal, Theme.Secondary);
                t.Cursor = System.Windows.Input.Cursors.Hand;
                t.Background = Brushes.Transparent;
                t.MouseEnter += (s, e) => t.Foreground = Theme.Primary;
                t.MouseLeave += (s, e) => t.Foreground = Theme.Secondary;
                t.MouseLeftButtonUp += (s, e) => { e.Handled = true; run(); };
                return t;
            }

            // A rounded square in a gradient with a white Segoe Fluent glyph
            static FrameworkElement Badge(string glyph, Color top, Color bottom, double size)
            {
                return new Border
                {
                    Width = size, Height = size, CornerRadius = new CornerRadius(size * 0.27),
                    Background = new LinearGradientBrush(top, bottom, 90),
                    HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top,
                    Child = new TextBlock { Text = glyph, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = size * 0.46, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
                };
            }

            static Color Shade(Color c) { return Color.FromRgb((byte)(c.R * 0.72), (byte)(c.G * 0.72), (byte)(c.B * 0.72)); }

            static TextBlock Words(string text, double size, FontWeight weight, Brush ink, FontFamily font = null)
            {
                return new TextBlock { Text = text, FontSize = size, FontWeight = weight, Foreground = ink, FontFamily = font ?? Theme.Text };
            }
        }

        static TextBlock With(this TextBlock t, Thickness margin) { t.Margin = margin; return t; }
    }
}
