// macOS-style menu bar menus: each status icon (Wi-Fi, Bluetooth, battery, sound, Control Center, the hidden tray
// icons) opens its own glass panel under the bar. One Dropdown window class draws them all; the builders below
// fill it. A panel closes when you click elsewhere, press Esc, or click its icon again.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using Windows.Devices.WiFi;
using Windows.Networking.Connectivity;

namespace Glass
{
    public class Dropdown : GlassWindow
    {
        static Dropdown current;
        static string lastKey;
        static DateTime closedAt;
        public readonly StackPanel Body = new StackPanel { Margin = new Thickness(6) };
        readonly double width;
        Action<Dropdown> fill; // (a warm panel takes the opener's)
        bool asleep; // a warm panel, hidden: nothing rebuilds it until it opens again
        bool closing;

        public static readonly FontFamily Icons = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");

        // The menus' glass ("Mac frost", picked by the user from three): blur (capture shrink factor), tint (<0 darker), rim light
        public static readonly double[] Look = { 28, -0.18, 0.25 };
        static readonly Brush On = Theme.OnFill, Ink = Theme.OnInk;

        // Opens the panel for key under anchor (null = top right), or closes it if it's the one open
        public static void Toggle(string key, FrameworkElement anchor, double width, Action<Dropdown> fill)
        {
            if (current != null) { bool same = lastKey == key; current.Dismiss(); if (same) return; }
            else if (lastKey == key && (DateTime.UtcNow - closedAt).TotalMilliseconds < 350) return; // that click is what closed it
            lastKey = key;
            Dropdown d;
            bool reuse = warm.TryGetValue(key, out d) && d.width == width && !d.IsVisible;
            if (!reuse) d = Make(key, width);
            d.fill = fill;
            current = d;
            d.Closed += (s, e) => { if (current == d) current = null; closedAt = DateTime.UtcNow; };
            if (!reuse) { d.Place(anchor); d.Rebuild(); d.Show(); d.Activate(); return; }
            // a warm window: the same HWND and glass, fresh content, the glass re-read before it shows (like a new window's Loaded)
            d.StopIdle();
            d.asleep = false;
            d.Place(anchor);
            d.Rebuild();
            d.Refresh();
            d.Topmost = false; d.Topmost = true; // (back on top of the other topmost windows)
            d.Show();
            d.SpringIn(0.95);
            d.Activate();
        }

        static Dropdown Make(string key, double width)
        {
            var d = new Dropdown(width) { PassOutside = true, ColourMenu = key, key = key }; // (Glass colour "Each menu its own")
            d.MotionArea = key.StartsWith("friday") ? "island" : key == "nc" ? "nc_open" : "menus"; // (Control Center opens like any menu; Notification Center its own way)
            if (key == "cc" || key == "nc" || key == "widgets") d.Morphs(); // (these grow and shrink in place: see Fit; nc / widgets asked by the nc-widgets session)
            if (Keeps(key))
            {
                Dropdown old;
                if (warm.TryGetValue(key, out old) && old != d && !old.IsVisible) old.Close();
                warm[key] = d;
            }
            return d;
        }

        public static void CloseAll() { if (current != null) current.Dismiss(); }
        public static bool IsOpen { get { return current != null; } }

        // ---- Warm panels (owner: "keep them warm"): Control Center and Notification Center aren't destroyed when they close,
        // only hidden, and the next opening reuses the window: making and first-drawing a new one cost 80-190 ms of UI stall plus
        // a 78-141 ms first frame on every opening (nc-widgets' run); the content itself is built again each time (2-45 ms).
        // Hidden: no content (cleared, so no timer, hook or animation runs), no clicks (SW_HIDE), no backdrop reads (GlassWindow
        // reads only while visible). Warm only after its first opening (a startup prewarm froze Glass 575 ms and the 10-minute timer undid it), freed after 10 minutes unused, when a game starts
        // (GpuMemory.Tick) and when the displays change (size, DPI). Glass colour and light/dark reach hidden windows too
        // (GlassWindow.Recolour / SetTint walk every loaded window) and the content is rebuilt on each opening.
        static readonly Dictionary<string, Dropdown> warm = new Dictionary<string, Dropdown>();
        static bool Keeps(string key) { return key == "cc"; } // (owner: Control Center only; a warm Notification Center measured no faster: 57 vs 53 ms)
        string key;
        System.Windows.Threading.DispatcherTimer idle;
        readonly ScrollViewer scroller;

        // Panels close as "Closed" for their builders' clean-up whether the window is destroyed or hidden: a hidden one raises it
        // too, and then forgets the handlers (they were for that opening)
        public new event EventHandler Closed;
        void Ended() { EventHandler c = Closed; Closed = null; if (c != null) c(this, EventArgs.Empty); }

        // Every hidden warm panel closed (a game started: its GPU memory goes with it; the displays changed)
        public static void FreeWarm()
        {
            foreach (Dropdown d in warm.Values.ToList()) if (!d.IsVisible) { warm.Remove(d.key); d.Close(); }
        }

        // Hidden and empty; closed for good after 10 minutes unused
        void Asleep()
        {
            asleep = true;
            Body.Children.Clear();
            Into = null;
            closing = false;
            scroller.ScrollToTop(); // (the next opening starts at the top, not where this one was scrolled)
            // back to small: Fit only grows a morphing window while it's open, so one long Notification Center left it screen-tall
            // (and its GPU surface with it) for every later opening; the next Fit sizes it again before it shows
            Root.Height = double.NaN;
            Height = 2 * Shadow + 1;
            Ended();
            if (idle == null)
            {
                idle = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMinutes(10) };
                idle.Tick += (s, e) => { StopIdle(); if (!IsVisible) Close(); }; // (Closed takes it off the warm list)
            }
            idle.Start(); // (no memory trim here: the next opening would fault its pages back in; Core trims every 2 min when idle)
        }
        void StopIdle() { if (idle != null) idle.Stop(); }

        static readonly bool displaysHooked = HookDisplays();
        static bool HookDisplays()
        {
            Microsoft.Win32.SystemEvents.DisplaySettingsChanged += (s, e) => { if (App.Wpf != null) App.Wpf.Dispatcher.BeginInvoke(new Action(FreeWarm)); };
            return true;
        }

        Dropdown(double width)
        {
            GC.KeepAlive(displaysHooked);
            this.width = width;
            GpuSeeThrough = true; // (its spring and growing height were copied by the CPU each frame)
            Topmost = true;
            Milk = Look[1];
            Highlight = Look[2];
            Radius = 16;
            Soften = (int)Look[0];
            GlassWidth = width;
            // Long menus (Notification Center, many networks) scroll with the wheel or touchpad; the bar stays hidden like macOS
            scroller = new ScrollViewer { Content = Body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly };
            Root.Children.Add(Theme.Rubber(scroller));
            Place(null);
            base.Closed += (s, e) => { StopIdle(); Dropdown w; if (key != null && warm.TryGetValue(key, out w) && w == this) warm.Remove(key); Ended(); };
            Deactivated += (s, e) => Dismiss();
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Dismiss(); };
            Loaded += (s, e) => { if (morph) Shape(target); SpringIn(0.95); };
        }

        // Under its menu bar icon (null: top right)
        void Place(FrameworkElement anchor)
        {
            double sw = SystemParameters.PrimaryScreenWidth, x = sw - 8 - width;
            if (anchor != null && PresentationSource.FromVisual(anchor) != null)
                x = anchor.PointToScreen(new Point(0, 0)).X / (MenuBar.Current != null ? MenuBar.Current.Dpi : App.SystemDpi);
            Left = Math.Max(6, Math.Min(sw - width - 6, x)) - Shadow;
            Top = (MenuBar.Current != null ? MenuBar.BarHeight : 0) + 5 - Shadow;
        }

        // ---- Control Center's height: the window is made as tall as it may ever get, once; the glass shape and a clip on the
        // content then follow the content's height, frame by frame while it changes (a shader value, a clip and the window
        // region: no layout, no window resize, no new glass picture). The rest of the menus keep Fit's older way.
        bool morph;
        double target, shown;
        int shapeRun;
        readonly RectangleGeometry shapeClip = new RectangleGeometry();
        public double Shown { get { return shown; } }

        void Morphs()
        {
            morph = true;
            CustomShape = true;
            shapeClip.RadiusX = shapeClip.RadiusY = Radius;
            Root.Clip = shapeClip;
        }

        void Shape(double h, bool cut = true)
        {
            shown = h;
            shapeClip.Rect = new Rect(0, 0, width, h);
            if (IsLoaded) PlaceGlassAt(new Rect(0, 0, width, h), Radius, cut);
        }

        // Springs the glass from where it is now to h (starting on the first frame drawn, so a slow rebuild doesn't eat the start)
        internal void ShapeTo(double h)
        {
            int run = ++shapeRun;
            double from = shown;
            if (!IsLoaded || !IsVisible || closing || Math.Abs(h - from) < 0.5 || !Motion.On("menus")) { Shape(h); return; }
            int ms = Motion.Ms("menus", 420);
            var ease = Motion.Smooth(ms);
            Stopwatch clock = null; int ticks = 0;
            EventHandler tick = null;
            tick = (s, e) =>
            {
                if (run != shapeRun || !IsVisible) { CompositionTarget.Rendering -= tick; return; }
                if (clock == null) { if (++ticks < 2) return; clock = Stopwatch.StartNew(); } // (from the 2nd frame, like CcLayout.Frames: the 1st draws the new content)
                double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms);
                Shape(from + (h - from) * ease.Progress(t), false); // (the window's shape was set once, below)
                if (t >= 1) { CompositionTarget.Rendering -= tick; Shape(h); }
            };
            CutTo(new Rect(0, 0, width, Math.Max(from, h) * 1.03 + 2)); // once for the whole glide: the taller of the two, plus the spring's overshoot
            CompositionTarget.Rendering += tick;
        }

        protected override Rect HitArea { get { return morph ? new Rect(0, 0, Root.ActualWidth, shown) : base.HitArea; } }

        // Fills the panel again (after a switch changes, a scan finishes...) and fits its height to the content
        public void Rebuild()
        {
            if (asleep || closing || fill == null) return; // (closing: a late StatusMenus.Later during the close spring ran the fill's clean-up over a newly opened menu)
            CcPerf.Rebuilds++;
            Body.Children.Clear();
            try { fill(this); } catch (Exception e) { Log.Write(e); }
            Fit();
        }

        // Exact size from the content (letting WPF size these windows itself sometimes made them screen-wide)
        public void Fit()
        {
            CcPerf.Fits++;
            Body.Measure(new Size(width, double.PositiveInfinity));
            double room = SystemParameters.PrimaryScreenHeight - (MenuBar.Current != null ? MenuBar.BarHeight : 0) - 24; // to just above the bottom edge
            double h = Math.Min(Body.DesiredSize.Height, room), was = Root.ActualHeight;
            if (morph)
            {
                // The window: as tall as the content plus room to grow, made taller (once, before a glide) only when the content
                // outgrows it, never shorter while open (a screen-tall 780 px gallery kept ~200 MB more GPU memory: nc-widgets' run)
                if (double.IsNaN(Root.Height) || Root.Height < Math.Min(room, h * 1.03 + 2))
                {
                    double tall = Math.Min(room, h + 200);
                    Root.Height = tall;
                    Height = tall + 2 * Shadow;
                }
                target = h;
                ShapeTo(h);
                return;
            }
            int n = ++fits;
            // iPhone style: an open menu springs to its new height (the window takes the bigger size first, the glass follows)
            if (Theme.IPhone && IsVisible && !closing && was > 0 && Math.Abs(h - was) > 2)
            {
                Height = Math.Max(was, h) + Math.Abs(h - was) * 0.08 + 2 * Shadow; // (room for the spring's overshoot)
                var a = new System.Windows.Media.Animation.DoubleAnimation(was, h, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Spring() };
                a.Completed += (s, e) => { if (n != fits) return; Root.BeginAnimation(HeightProperty, null); Root.Height = h; Height = h + 2 * Shadow; };
                Root.BeginAnimation(HeightProperty, a);
                return;
            }
            Root.BeginAnimation(HeightProperty, null);
            Root.Height = h;
            Height = Root.Height + 2 * Shadow;
        }
        int fits; // (a newer Fit wins over a spring still running)

        public void Dismiss()
        {
            if (closing || !IsVisible) return;
            closing = true;
            SpringOut(0.97, () =>
            {
                Dropdown w;
                if (key != null && warm.TryGetValue(key, out w) && w == this) { Hide(); Asleep(); } // (a warm panel: hidden, kept)
                else Close();
            });
        }

        public void Add(UIElement e) { (Into ?? Body).Children.Add(e); }
        public Panel Into; // while set, Add puts rows here (Control Center fills a tile's in-place view with another menu's builder)

        // Its rows, for a staggered opening: a plain list inside (Notification Center's cards) counts row by row
        protected override IEnumerable<UIElement> Rows()
        {
            foreach (UIElement c in Body.Children)
            {
                var list = c as StackPanel;
                if (list != null && list.Background == null) { foreach (UIElement r in list.Children) yield return r; }
                else yield return c;
            }
        }

        // ---------------------------------------------------------- pieces the menus are made of

        public static TextBlock Text(string s, double size, Brush color, bool bold)
        {
            return new TextBlock { Text = s, FontFamily = Theme.Text, FontSize = size, Foreground = color, FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        }

        public static TextBlock Glyph(string g, double size, Brush color)
        {
            return new TextBlock { Text = g, FontFamily = Icons, FontSize = size, Foreground = color, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
        }

        // Bold title on the left, an optional control (a switch, a percentage) on the right
        public static FrameworkElement Header(string title, UIElement right)
        {
            var dp = new DockPanel { Margin = new Thickness(10, 6, 8, 6) };
            if (right != null) { DockPanel.SetDock(right, System.Windows.Controls.Dock.Right); dp.Children.Add(right); }
            dp.Children.Add(Text(title, 13.5, Theme.Primary, true));
            return dp;
        }

        public static FrameworkElement Section(string title)
        {
            var t = Text(title, 11.5, Theme.Secondary, true);
            t.Margin = new Thickness(10, 8, 10, 3);
            return t;
        }

        public static FrameworkElement Info(string text)
        {
            var t = Text(text, 12.5, Theme.Secondary, false);
            t.Margin = new Thickness(10, 2, 10, 2);
            return t;
        }

        public static FrameworkElement Line()
        {
            return new Rectangle { Height = 1, Margin = new Thickness(10, 5, 10, 5), Fill = Theme.Faint };
        }

        // A menu row: round icon (glyph), name, detail on the right. click = null: not clickable
        public static Border Row(string glyph, string name, string detail, bool lit, Action click)
        {
            var dp = new DockPanel();
            if (glyph != null)
            {
                var c = new Grid { Width = 26, Height = 26, Margin = new Thickness(0, 0, 10, 0) };
                c.Children.Add(new Ellipse { Fill = lit ? On : Theme.FillHover });
                c.Children.Add(Glyph(glyph, 12, lit ? Ink : Theme.Primary));
                DockPanel.SetDock(c, System.Windows.Controls.Dock.Left);
                dp.Children.Add(c);
            }
            if (detail != null)
            {
                var d = Text(detail, 12, Theme.Secondary, false);
                d.Margin = new Thickness(8, 0, 0, 0);
                DockPanel.SetDock(d, System.Windows.Controls.Dock.Right);
                dp.Children.Add(d);
            }
            dp.Children.Add(Text(name, 13, Theme.Primary, false));
            var b = new Border { Padding = new Thickness(8, 4, 10, 4), CornerRadius = new CornerRadius(8), Child = dp };
            if (click == null) return b;
            Theme.Hover(b, Brushes.Transparent);
            b.Cursor = Cursors.Hand;
            b.MouseLeftButtonUp += (s, e) => { try { click(); } catch (Exception ex) { Log.Write(ex); } };
            return b;
        }

        // "… Settings…" at the bottom: closes the menu and opens that page of Windows Settings
        public static Border Link(string text, string target)
        {
            var b = Row(null, text, null, false, () => { CloseAll(); Catalog.Open(target); });
            b.Padding = new Thickness(10, 5, 10, 5);
            return b;
        }

        // macOS switch: white with a dark knob on the right when on
        public static Border Switch(bool on, Action flip)
        {
            var knob = new Ellipse { Width = 16, Height = 16, Fill = on ? Ink : Brushes.White, HorizontalAlignment = on ? HorizontalAlignment.Right : HorizontalAlignment.Left, Margin = new Thickness(2) };
            var b = new Border { Width = 36, Height = 20, CornerRadius = new CornerRadius(10), Background = on ? On : Theme.FillHover, Child = knob, Cursor = Cursors.Hand };
            b.MouseLeftButtonUp += (s, e) =>
            {
                e.Handled = true;
                if (b.Tag != null) return; // (still sliding)
                Action run = () => { try { flip(); } catch (Exception ex) { Log.Write(ex); } };
                if (!Motion.Flip(b, knob, !on, on ? Theme.FillHover : On, "switches", run)) run(); // (it slides, then the menu redraws it)
            };
            return b;
        }

        // A rounded card for Control Center modules
        public static Border Card(UIElement child)
        {
            return new Border { CornerRadius = new CornerRadius(16), Background = Theme.Fill, Padding = new Thickness(6), Margin = new Thickness(0, 0, 0, 8), Child = child };
        }
    }

    // ---------------------------------------------------------------- the menus

    public static class StatusMenus
    {
        // ---- Wi-Fi: on/off, the network you're on, nearby networks (click to join; new ones ask for the password)

        static WiFiAdapter adapter;
        static bool scanning;
        static DateTime scanned; // last scan finished: rescans at most every 15 s while the menu is open
        static HashSet<string> saved = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        static string joining, message; // network being joined and the last result line
        static WiFiAvailableNetwork askFor; // network whose password box is open

        public static void WiFi(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Wifi);
            speed.Stop(); // (Live starts it again while still connected)
            d.Add(Dropdown.Header("Wi-Fi", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Wifi); Later(d, 1200); })));
            if (Radios.Wifi != null && on)
            {
                int bars;
                string now = Net.Name(out bars);
                if (now != null && bars >= 0)
                {
                    d.Add(Dropdown.Section("Connected"));
                    d.Add(Dropdown.Row("", now, null, true, null));
                    Live(d);
                }
                Networks(d, now);
                if (message != null) d.Add(Dropdown.Info(message));
                if (adapter == null) Find(d);
                else if (!scanning && askFor == null && (DateTime.UtcNow - scanned).TotalSeconds > 15) Scan(d); // never while you type a password
            }
            Tools(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Wi-Fi Settings…", "ms-settings:network-wifi"));
        }

        // Live ↓/↑ speed and link details under the network you're on. The interface and netsh's details are read once
        // per open off the UI thread; the byte counters are sampled each second only while this menu is open.
        static readonly System.Windows.Threading.DispatcherTimer speed = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        static System.Net.NetworkInformation.NetworkInterface nic;
        static long lastRx, lastTx;
        static DateTime lastAt;
        static string rates, details;
        static TextBlock ratesLabel, detailsLabel; // the ones in the current build of the menu (a scan rebuilds it)
        static Dropdown liveFor;

        static void Live(Dropdown d)
        {
            if (liveFor != d)
            {
                liveFor = d;
                nic = null;
                rates = "↓ …   ↑ …";
                details = "…";
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    var n = NetTools.Active();
                    string s = NetTools.Details(n);
                    d.Dispatcher.BeginInvoke(new Action(() => { if (liveFor != d) return; nic = n; details = s; detailsLabel.Text = s; lastAt = DateTime.MinValue; Sample(null, null); }));
                });
            }
            d.Add(ratesLabel = Under(rates));
            d.Add(detailsLabel = Under(details));
            speed.Tick -= Sample;
            speed.Tick += Sample;
            speed.Start();
            d.Closed -= StopLive;
            d.Closed += StopLive;
        }

        static TextBlock Under(string text)
        {
            var t = (TextBlock)Dropdown.Info(text);
            t.FontSize = 11.5;
            t.Margin = new Thickness(44, 0, 10, 1); // lined up with the network name above
            return t;
        }

        static void Sample(object s, EventArgs e)
        {
            long rx, tx;
            DateTime at = DateTime.UtcNow;
            if (nic == null || !NetTools.Bytes(nic, out rx, out tx)) return;
            if (lastAt != DateTime.MinValue)
            {
                double sec = Math.Max(0.1, (at - lastAt).TotalSeconds);
                ratesLabel.Text = rates = "↓ " + NetTools.Rate(Math.Max(0, rx - lastRx) / sec) + "   ↑ " + NetTools.Rate(Math.Max(0, tx - lastTx) / sec);
            }
            lastRx = rx; lastTx = tx; lastAt = at;
        }

        internal static void StopLive(object s, EventArgs e) { speed.Stop(); nic = null; liveFor = null; }

        // Network tools: each runs off the UI thread and shows its result in its row for a few seconds;
        // the ones that drop the connection (Renew, Reset) want a second click
        static readonly Dictionary<string, string> toolStatus = new Dictionary<string, string>();
        static readonly Dictionary<string, TextBlock> toolLabels = new Dictionary<string, TextBlock>();
        const string Confirm = "Click again to confirm", Working = "Working…";

        static Dropdown toolsOpenIn; // folded each time the menu opens; a click on the row unfolds them in this menu

        static void Tools(Dropdown d)
        {
            bool open = toolsOpenIn == d;
            d.Add(Dropdown.Row(null, "Network Tools", open ? "⌄" : "›", false, () => { toolsOpenIn = open ? null : d; d.Rebuild(); }));
            if (!open) return;
            Tool(d, "", "Flush DNS", "", false, NetTools.FlushDns);
            Tool(d, "", "Renew IP", "drops Wi-Fi a few seconds", true, NetTools.RenewIp);
            Tool(d, "", "Reset Winsock…", "needs a restart", true, NetTools.ResetWinsock);
            Tool(d, "", "Copy IP Address", "", false, null);
            d.Add(Dropdown.Row("", "Speed Test", "fast.com", false, () => { Dropdown.CloseAll(); Catalog.Open("https://fast.com"); }));
        }

        // work == null: Copy IP Address (the clipboard wants the UI thread)
        static void Tool(Dropdown d, string glyph, string name, string hint, bool confirm, Func<string> work)
        {
            string status;
            toolStatus.TryGetValue(name, out status);
            Border row = Dropdown.Row(glyph, name, status ?? hint, false, () =>
            {
                string now;
                toolStatus.TryGetValue(name, out now);
                if (now == Working) return;
                if (work == null)
                {
                    string ip = NetTools.Ip(NetTools.Active());
                    try { if (ip == null) throw new InvalidOperationException("no IPv4 address"); Clipboard.SetText(ip); ToolStatus(name, "Copied " + ip, 3000); }
                    catch (Exception ex) { Log.Write(ex); ToolStatus(name, "Failed", 3000); }
                    return;
                }
                if (confirm && now != Confirm) { ToolStatus(name, Confirm, 4000); return; }
                ToolStatus(name, Working, 0);
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    string r;
                    try { r = work(); } catch (Exception ex) { Log.Write(ex); r = "Failed"; }
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => ToolStatus(name, r, r == "Restart to finish" ? 0 : 4000)));
                });
            });
            var label = (TextBlock)((DockPanel)row.Child).Children[1]; // the detail on the right
            label.Tag = hint;
            toolLabels[name] = label;
            d.Add(row);
        }

        // Shows text in the tool's row; after ms (> 0) it goes back to the hint unless something replaced it
        static void ToolStatus(string name, string text, int ms)
        {
            toolStatus[name] = text;
            TextBlock label;
            if (toolLabels.TryGetValue(name, out label)) label.Text = text ?? (string)label.Tag;
            if (ms <= 0) return;
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); string cur; if (toolStatus.TryGetValue(name, out cur) && cur == text) ToolStatus(name, null, 0); };
            t.Start();
        }

        static void Networks(Dropdown d, string current)
        {
            if (adapter == null || adapter.NetworkReport == null) { d.Add(Dropdown.Info(scanning ? "Looking for networks…" : "Wi-Fi adapter not available")); return; }
            var nets = adapter.NetworkReport.AvailableNetworks
                .Where(n => !string.IsNullOrEmpty(n.Ssid) && n.Ssid != current)
                .GroupBy(n => n.Ssid).Select(g => g.OrderByDescending(n => n.SignalBars).First())
                .OrderByDescending(n => n.SignalBars).Take(10).ToList();
            if (nets.Count == 0) { d.Add(Dropdown.Section("Other Networks")); d.Add(Dropdown.Info(scanning ? "Looking for networks…" : "No networks found (Location must be on for apps)")); return; }
            // Networks you've joined before first, like macOS
            var known = nets.Where(n => saved.Contains(n.Ssid)).ToList();
            if (known.Count > 0) { d.Add(Dropdown.Section("Known Networks")); foreach (WiFiAvailableNetwork n in known) NetworkRow(d, n); }
            if (known.Count < nets.Count) { d.Add(Dropdown.Section("Other Networks")); foreach (WiFiAvailableNetwork n in nets.Except(known)) NetworkRow(d, n); }
        }

        static void NetworkRow(Dropdown d, WiFiAvailableNetwork n)
        {
            {
                WiFiAvailableNetwork net = n;
                bool icons = IconColors.On("wifi_menu"); // Settings > General "Icon Colours": signal bars and a lock glyph
                string detail = joining == n.Ssid ? "Joining…" : Secured(n) && !icons ? "\U0001F512" : null;
                Border row = Dropdown.Row("", n.Ssid, detail, false, () => Join(d, net, null));
                var dp = (DockPanel)row.Child;
                var circle = (Grid)dp.Children[0];
                if (!icons) ((TextBlock)circle.Children[1]).Opacity = 0.35 + 0.13 * n.SignalBars; // fainter = weaker
                else
                {
                    circle.Children.RemoveAt(1);
                    var bars = BarIcons.Wifi(n.SignalBars);
                    BarIcons.Ink(bars, Theme.Primary);
                    circle.Children.Add(new Viewbox { Width = 14, Height = 14, Child = bars });
                    if (detail == null && Secured(n))
                    {
                        var lockGlyph = Dropdown.Glyph("\uE72E", 11, Theme.Secondary);
                        lockGlyph.Margin = new Thickness(8, 0, 0, 0);
                        DockPanel.SetDock(lockGlyph, System.Windows.Controls.Dock.Right);
                        dp.Children.Insert(1, lockGlyph);
                    }
                }
                d.Add(row);
                if (askFor != null && askFor.Ssid == n.Ssid) d.Add(PasswordBox(d, net));
            }
        }

        static bool Secured(WiFiAvailableNetwork n)
        {
            var t = n.SecuritySettings.NetworkAuthenticationType;
            return t != NetworkAuthenticationType.Open80211 && t != NetworkAuthenticationType.None;
        }

        // The password field under a network: Enter or Join connects; the password only goes to Windows
        static FrameworkElement PasswordBox(Dropdown d, WiFiAvailableNetwork net)
        {
            var box = new System.Windows.Controls.PasswordBox { Height = 28, FontSize = 13, Padding = new Thickness(8, 4, 8, 4), Background = Theme.FillHover, Foreground = Theme.Primary, CaretBrush = Theme.Primary, BorderThickness = new Thickness(0), VerticalContentAlignment = VerticalAlignment.Center };
            Action join = () => { if (box.Password.Length > 0) Join(d, net, box.Password); };
            box.KeyDown += (s, e) => { if (e.Key == Key.Enter) join(); };
            var button = Dropdown.Row(null, "Join", null, true, join);
            button.Margin = new Thickness(6, 0, 0, 0);
            button.Background = Theme.FillHover;
            DockPanel.SetDock(button, System.Windows.Controls.Dock.Right);
            var dp = new DockPanel { Margin = new Thickness(44, 2, 10, 6) };
            dp.Children.Add(button);
            dp.Children.Add(new Border { CornerRadius = new CornerRadius(7), ClipToBounds = true, Child = box });
            d.Dispatcher.BeginInvoke(new Action(() => box.Focus()), System.Windows.Threading.DispatcherPriority.Input);
            return dp;
        }

        // Saved and open networks join straight away; a new secured one shows the password field first
        static void Join(Dropdown d, WiFiAvailableNetwork net, string password)
        {
            if (password == null && Secured(net) && !saved.Contains(net.Ssid)) { askFor = net; message = null; d.Rebuild(); return; }
            joining = net.Ssid;
            message = null;
            askFor = null;
            d.Rebuild();
            global::Windows.Foundation.IAsyncOperation<WiFiConnectionResult> op;
            try
            {
                op = password == null
                    ? adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic)
                    : adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic, new global::Windows.Security.Credentials.PasswordCredential { Password = password });
            }
            catch (Exception e) { Log.Write(e); joining = null; message = "Couldn't join " + net.Ssid; d.Rebuild(); return; } // (it stayed on "Joining..." forever)
            WinRt.Then(op, r =>
            {
                joining = null;
                switch (r.ConnectionStatus)
                {
                    case WiFiConnectionStatus.Success: message = null; saved.Add(net.Ssid); d.Dismiss(); return;
                    case WiFiConnectionStatus.InvalidCredential: message = "Wrong password for " + net.Ssid; askFor = net; break;
                    case WiFiConnectionStatus.NetworkNotAvailable: message = net.Ssid + " is out of range"; break;
                    case WiFiConnectionStatus.Timeout: message = "Couldn't reach " + net.Ssid + " (timed out)"; break;
                    default: message = "Couldn't join " + net.Ssid + " (try Wi-Fi Settings)"; break;
                }
                if (d.IsVisible) d.Rebuild(); // (closed meanwhile: a rebuild restarted the speed timer for good)
            }, () => { joining = null; message = "Couldn't join " + net.Ssid; if (d.IsVisible) d.Rebuild(); });
        }

        // The Wi-Fi adapter (once), then a fresh scan
        static void Find(Dropdown d)
        {
            scanning = true;
            ThreadPool.QueueUserWorkItem(_ => LoadSaved());
            WinRt.Then(WiFiAdapter.RequestAccessAsync(), access =>
            {
                if (access != WiFiAccessStatus.Allowed) { scanning = false; message = "Glass isn't allowed to use Wi-Fi (Settings > Privacy > Location)"; Later(d, 0); return; }
                WinRt.Then(WiFiAdapter.FindAllAdaptersAsync(), list =>
                {
                    adapter = list.FirstOrDefault();
                    scanning = false;
                    if (adapter != null) Scan(d); else Later(d, 0);
                });
            });
        }

        static void Scan(Dropdown d)
        {
            scanning = true;
            WinRt.Then(adapter.ScanAsync(), () => { scanning = false; scanned = DateTime.UtcNow; if (askFor == null) Later(d, 0); }); // (a redraw would wipe a password being typed)
        }

        // Names of saved Wi-Fi networks ("All User Profile : Home5G"; English Windows wording)
        static void LoadSaved()
        {
            try
            {
                string output = NetTools.Run("netsh.exe", "wlan show profiles").Item2;
                if (output.Length == 0) return; // (it failed: the list stays as it was)
                var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (Match m in Regex.Matches(output, @"Profile\s*:\s*(.+?)\s*$", RegexOptions.Multiline)) names.Add(m.Groups[1].Value);
                saved = names;
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Rebuild the panel after ms (if it's still open); Control Center uses it too
        internal static void Later(Dropdown d, int ms)
        {
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(Math.Max(1, ms)) };
            t.Tick += (s, e) => { t.Stop(); if (d.IsVisible) d.Rebuild(); };
            t.Start();
        }

        // ---- Bluetooth: on/off, paired devices (click headphones to connect/disconnect), nearby devices to pair (BtConnect.cs)

        static List<KeyValuePair<string, int>> btLevels = new List<KeyValuePair<string, int>>();
        static DateTime btLevelsAt;

        public static void Bluetooth(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Bt);
            d.Add(Dropdown.Header("Bluetooth", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Bt); Later(d, 1200); })));
            if (on)
            {
                BtConnect.Open(d);
                // (read at most every 5 s: the menu rebuilds up to twice a second while it scans for nearby devices)
                if ((DateTime.UtcNow - btLevelsAt).TotalSeconds > 5) { btLevels = Glass.Bluetooth.Levels(); btLevelsAt = DateTime.UtcNow; }
                var levels = btLevels;
                // One row per device (some pair as both classic and LE), connected ones first
                var mine = Glass.Bluetooth.Paired().GroupBy(p => p.Item2).Select(g => g.OrderByDescending(p => p.Item4).First())
                    .OrderByDescending(p => p.Item4).ThenBy(p => p.Item2).ToList();
                d.Add(Dropdown.Section("My Devices"));
                foreach (var p in mine)
                {
                    var dev = p;
                    string glyph = BtConnect.Audio.Contains(p.Item3) ? "\uE7F6" : Regex.IsMatch(p.Item2, "controller|gamepad", RegexOptions.IgnoreCase) ? "\uE7FC" : "\uE702";
                    int level = -1;
                    foreach (KeyValuePair<string, int> l in levels) if (Glass.Bluetooth.Same(l.Key, p.Item2)) level = l.Value;
                    string detail = BtConnect.Status(p.Item1, p.Item4) ?? (p.Item4 ? (level >= 0 ? level + "%" : "Connected") : null);
                    Border row = Dropdown.Row(glyph, p.Item2, detail, p.Item4, () => BtConnect.Click(dev.Item1, dev.Item3, dev.Item4));
                    if (!p.Item4) row.Opacity = 0.6; // not connected: dimmer, like macOS
                    d.Add(row);
                }
                if (mine.Count == 0) d.Add(Dropdown.Info("No paired devices"));
                var names = new HashSet<string>(mine.Select(p => p.Item2), StringComparer.OrdinalIgnoreCase); // (paired devices also advertise over LE)
                var near = BtConnect.Nearby().Where(i => !names.Contains(i.Name)).Take(8).ToList();
                d.Add(Dropdown.Section("Nearby Devices"));
                foreach (var i in near) { var dev = i; d.Add(Dropdown.Row("\uE702", i.Name, BtConnect.Status(i.Id, false), false, () => BtConnect.Pair(dev))); }
                if (near.Count == 0) d.Add(Dropdown.Info("Looking for devices…"));
            }
            else BtConnect.Stop();
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Bluetooth Settings…", "ms-settings:bluetooth"));
        }

        // ---- Battery: level, power source, time left, the power mode (from G-Helper), settings

        public static void Battery(Dropdown d)
        {
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            int pct = (int)Math.Round(ps.BatteryLifePercent * 100);
            bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            bool charging = (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0;
            Color? ink = BatteryColor(pct, plugged, PowerMode());
            d.Add(Dropdown.Header("Battery", Dropdown.Text(pct + "%", 13.5, ink.HasValue ? new SolidColorBrush(ink.Value) : Theme.Primary, true)));
            d.Add(Dropdown.Info("Power Source: " + (plugged ? "Power Adapter" : "Battery")));
            if (plugged) d.Add(Dropdown.Info(Charge.Status(pct, charging)));
            else if (ps.BatteryLifeRemaining > 0) d.Add(Dropdown.Info(ps.BatteryLifeRemaining / 3600 + " h " + ps.BatteryLifeRemaining % 3600 / 60 + " min remaining"));
            string mode = PowerMode();
            if (mode != null)
            {
                d.Add(Dropdown.Section("Power Mode"));
                TrayIcon picker = ModePicker();
                int active;
                string exe = PowerTarget(out active);
                // One row for the current plan; "Change" unfolds the others in place (folded again each time the menu opens)
                bool open = modesOpenIn == d;
                d.Add(ModeColor(Dropdown.Row(ModeGlyph(mode), mode, open ? "Change \u2304" : "Change \u203A", false, () => { modesOpenIn = open ? null : d; d.Closed -= ModesClosed; d.Closed += ModesClosed; d.Rebuild(); }), mode, true));
                if (open)
                {
                    // Each mode switches at once: ModePicker.exe --mode <slot> sends G-Helper's own hotkey and exits (no window)
                    foreach (KeyValuePair<string, int> m in PowerModes())
                    {
                        int slot = m.Value;
                        d.Add(ModeColor(Dropdown.Row(ModeGlyph(m.Key), m.Key, ModeDetail(slot, m.Key, slot == active), slot == active,
                            exe == null || slot == active ? (Action)null : () => { modesOpenIn = null; Dropdown.CloseAll(); SetPowerMode(exe, slot); }), m.Key, slot == active));
                    }
                    if (picker != null)
                        d.Add(Dropdown.Row("\uE712", "More options…", null, false, () => { modesOpenIn = null; Dropdown.CloseAll(); POINT p; Native.GetCursorPos(out p); TrayService.Click(picker, false, p); }));
                }
            }
            Energy.AddTo(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Battery Settings…", "ms-settings:batterysaver"));
        }

        static Dropdown modesOpenIn; // the menu whose plan list is unfolded
        static void ModesClosed(object s, EventArgs e) { if (modesOpenIn == s) modesOpenIn = null; } // (a closed menu isn't kept alive)

        // The same icons ModePicker uses for each plan
        // Settings > General "Icon Colours" > Power mode: the mode's own colour, filled when it's the one on, else its glyph
        static Border ModeColor(Border row, string mode, bool current)
        {
            Color? c = IconColors.Mode(mode);
            var g = ((Panel)row.Child).Children[0] as Grid;
            if (!c.HasValue || g == null) return row;
            if (current) { ((Ellipse)g.Children[0]).Fill = IconColors.Brush(c.Value); ((TextBlock)g.Children[1]).Foreground = c.Value == IconColors.Yellow ? Brushes.Black : Brushes.White; }
            else ((TextBlock)g.Children[1]).Foreground = IconColors.Brush(c.Value);
            return row;
        }

        public static string ModeGlyph(string mode)
        {
            switch (mode)
            {
                case "Silent": return "\uE708";
                case "Gaming": case "Gaming on battery": return "\uE7FC";
                case "Turbo": return "\uE945";
                case "Work": return "\uE821";
                case "Max Battery": return "\uE7E8";
                default: return "\uE713";
            }
        }

        // The modes G-Helper has direct hotkeys for (slots 0-4): the built-in three, plus "Work" and "Max Battery" when it has them
        internal static List<KeyValuePair<string, int>> PowerModes()
        {
            var list = new List<KeyValuePair<string, int>> {
                new KeyValuePair<string, int>("Silent", 2), new KeyValuePair<string, int>("Gaming", 0), new KeyValuePair<string, int>("Turbo", 1) };
            string cfg = "";
            try { cfg = System.IO.File.ReadAllText(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"GHelper\config.json")); } catch { }
            foreach (Match m in Regex.Matches(cfg, "\"mode_name_([34])\"\\s*:\\s*\"([^\"]*)\""))
            {
                string name = m.Groups[2].Value;
                if (name == "Plugged In") list.Add(new KeyValuePair<string, int>("Work", int.Parse(m.Groups[1].Value)));
                else if (name == "Max Battery") list.Add(new KeyValuePair<string, int>("Max Battery", int.Parse(m.Groups[1].Value)));
            }
            return list;
        }

        // ModePicker.exe next to Glass's folder, for when its tray icon isn't there to ask
        // Where a power-mode change goes: ModePicker.exe at its fixed install path, beside Glass (never a tray process's own exe:
        // any process named ModePicker.exe would have been run, elevated, with --mode); null when it isn't there. active: G-Helper's slot now
        // What ModePicker's --mode also does to the GPU (its SwitchMode): Silent (slot 2) and Max Battery go Eco, RTX off;
        // Balanced (0) and Turbo (1) go Standard, RTX on; other custom modes leave it. Shown beside each choice (owner: "label it")
        internal static string Gpu(int slot, string name)
        {
            return slot == 2 || name == "Max Battery" ? "RTX off" : slot == 0 || slot == 1 ? "RTX on" : null;
        }
        internal static string ModeDetail(int slot, string name, bool active)
        {
            string g = Gpu(slot, name);
            return !active ? g : g == null ? "✓" : g + "  ✓";
        }

        internal static string PowerTarget(out int active) { active = Charge.GHelper("performance_mode"); return ModePickerExe(); }

        internal static string ModePickerExe()
        {
            string exe = System.IO.Path.GetFullPath(System.IO.Path.Combine(AppDomain.CurrentDomain.BaseDirectory, @"..\ModePicker.exe"));
            return System.IO.File.Exists(exe) ? exe : null;
        }

        internal static void SetPowerMode(string exe, int slot)
        {
            try { using (Process.Start(new ProcessStartInfo(exe, "--mode " + slot) { UseShellExecute = false, CreateNoWindow = true })) { } }
            catch (Exception e) { Log.Write("power mode: " + e.GetType().Name); }
        }

        public static TrayIcon ModePicker()
        {
            return TrayService.Shown.FirstOrDefault(t => t.Exe.EndsWith("\\ModePicker.exe", StringComparison.OrdinalIgnoreCase));
        }

        // G-Helper's active mode, read from its config (names as ModePicker shows them)
        // The battery's colour, iOS style: green on the charger, yellow in Energy Saver or the Max Battery plan, red at 20% or
        // less on battery; null = the normal ink. Deeper shades on the light bar, so each reads on light grey as on black
        public static Color? BatteryColor(int pct, bool plugged, string mode)
        {
            if (!IconColors.On("battery")) return null; // (IconColors' shades: deeper on the light bar)
            if (plugged) return IconColors.Green;
            if (Toggles.EnergySaver || mode == "Max Battery") return IconColors.Yellow;
            if (pct <= 20) return IconColors.Red;
            return null;
        }

        public static string PowerMode()
        {
            switch (Charge.GHelper("performance_mode"))
            {
                case -1: return null;
                case 0: return "Gaming";
                case 1: return "Turbo";
                case 2: return "Silent";
                case 3: return "Work";
                case 4: return "Max Battery";
                case 5: return "Gaming on battery";
                default: return "Custom";
            }
        }

        // ---- Sound: volume, per-app volume, outputs and microphones (click switches the default in place)

        public static void Sound(Dropdown d)
        {
            d.Add(Dropdown.Header("Sound", null));
            var slider = new PillSlider("") { Margin = new Thickness(10, 2, 10, 6) };
            slider.Set(Volume.Level, false);
            slider.Changed = v => { Volume.Level = v; slider.Glyph = v < 0.01 ? "" : ""; };
            d.Add(slider);
            var more = Dropdown.Row(null, "Apps", showApps ? "" : "", false, () => { showApps = !showApps; d.Rebuild(); }); // chevron down / right
            var chevron = (TextBlock)((DockPanel)more.Child).Children[0];
            chevron.FontFamily = Dropdown.Icons;
            chevron.FontSize = 10;
            more.Padding = new Thickness(10, 5, 10, 5);
            d.Add(more);
            d.Closed -= FreeApps;
            d.Closed += FreeApps;
            if (showApps)
            {
                List<Volume.AppAudio> apps = Volume.Apps();
                foreach (Volume.AppAudio a in apps) d.Add(AppRow(a));
                if (apps.Count == 0) d.Add(Dropdown.Info("No apps are using sound"));
            }
            d.Add(Dropdown.Section("Output"));
            foreach (Tuple<string, bool, string> o in Volume.Devices(false))
            {
                string id = o.Item3;
                d.Add(Dropdown.Row(o.Item1.IndexOf("Headphone", StringComparison.OrdinalIgnoreCase) >= 0 || o.Item1.IndexOf("WH-", StringComparison.OrdinalIgnoreCase) >= 0 ? "\uE7F6" : "\uE7F5",
                    o.Item1, o.Item2 ? "\u2713" : null, o.Item2, () => { Volume.SetDefault(id); d.Rebuild(); }));
            }
            Input(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Sound Settings…", "ms-settings:sound"));
        }

        static bool showApps; // the per-app list under the volume slider, unfolded or not (kept between opens)
        static void FreeApps(object s, EventArgs e) { Volume.ReleaseApps(); }

        // Microphones (click = make it the default), then the default one's mute button and live level
        static readonly System.Windows.Threading.DispatcherTimer meter = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(66) };
        static EventHandler meterTick;

        static void Input(Dropdown d)
        {
            var mics = Volume.Devices(true);
            d.Add(Dropdown.Section("Input"));
            foreach (Tuple<string, bool, string> m in mics)
            {
                string id = m.Item3;
                d.Add(Dropdown.Row("", m.Item1, m.Item2 ? "✓" : null, m.Item2, () => { Volume.SetDefault(id); d.Rebuild(); }));
            }
            if (mics.Count == 0) { d.Add(Dropdown.Info("No microphone")); meter.Stop(); return; }
            Volume.WatchMic();
            bool muted = Volume.MicMuted;
            var glyph = Dropdown.Glyph(muted ? "" : "", 13, Theme.Primary); // mic off / mic
            var mute = Theme.Hover(new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = glyph, Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 8, 0), ToolTip = "Mute microphone" }, Brushes.Transparent);
            var level = new Border { Height = 6, Width = 0, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left, Background = Theme.Primary };
            var track = new Grid { VerticalAlignment = VerticalAlignment.Center, Opacity = muted ? 0.35 : 1 };
            track.Children.Add(new Border { Height = 6, CornerRadius = new CornerRadius(3), Background = Theme.FillHover });
            track.Children.Add(level);
            mute.MouseLeftButtonUp += (s, e) => { muted = !muted; Volume.SetMicMute(muted); glyph.Text = muted ? "" : ""; track.Opacity = muted ? 0.35 : 1; e.Handled = true; };
            var dp = new DockPanel { Margin = new Thickness(8, 2, 14, 4) };
            DockPanel.SetDock(mute, System.Windows.Controls.Dock.Left);
            dp.Children.Add(mute);
            dp.Children.Add(track);
            d.Add(dp);
            // Polled only while this menu is open; square root so normal speech (peaks ~0.05-0.3) moves the bar visibly
            meter.Tick -= meterTick;
            meterTick = (s, e) => level.Width = track.ActualWidth * Math.Sqrt(Math.Min(1, Volume.MicPeak()));
            meter.Tick += meterTick;
            meter.Start();
            d.Closed -= StopMeter;
            d.Closed += StopMeter;
        }

        static void StopMeter(object s, EventArgs e) { meter.Stop(); Volume.ReleaseMeter(); }

        // App icon, its name over its own slider, a mute button; changes apply as you drag
        static FrameworkElement AppRow(Volume.AppAudio a)
        {
            ImageSource img = a.Path != null ? Icons.Get(a.Path, 48) : null; // (drawn at 22 units = 44 px here)
            FrameworkElement icon = a.Name == Friday.Name ? Friday.Logo(20, Theme.Primary)
                : img != null ? new Image { Source = img, Width = 22, Height = 22 } : (FrameworkElement)Dropdown.Glyph("", 16, Theme.Primary);
            icon.Width = 22;
            icon.VerticalAlignment = VerticalAlignment.Bottom; // level with the slider, under the name
            icon.Margin = new Thickness(0, 0, 10, 0);
            bool muted = a.Muted;
            var slider = new PillSlider("") { Height = 22, Opacity = muted ? 0.45 : 1 };
            slider.Set(a.Level, false);
            var glyph = Dropdown.Glyph(muted ? "" : "", 13, Theme.Primary);
            var mute = Theme.Hover(new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = glyph, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(6, 0, 0, -3) }, Brushes.Transparent);
            Action<bool> setMute = m => { muted = a.Muted = m; glyph.Text = m ? "" : ""; slider.Opacity = m ? 0.45 : 1; };
            mute.MouseLeftButtonUp += (s, e) => { setMute(!muted); e.Handled = true; };
            slider.Changed = v => { a.Level = v; if (muted && v > 0) setMute(false); }; // dragging unmutes, like Windows' mixer
            var dp = new DockPanel { Margin = new Thickness(10, 2, 10, 4) };
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(mute, System.Windows.Controls.Dock.Right);
            dp.Children.Add(icon);
            dp.Children.Add(mute);
            var stack = new StackPanel();
            var name = Dropdown.Text(a.Name, 12, Theme.Secondary, false);
            name.Margin = new Thickness(2, 0, 0, 2);
            stack.Children.Add(name);
            stack.Children.Add(slider);
            dp.Children.Add(stack);
            return dp;
        }
    }
    // (Control Center: CcLayout.cs)
}
