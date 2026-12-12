// Menu bar: a slim Liquid Glass bar across the top, like macOS. Left: the Glass menu and the app in front.
// Right: tray icons (Discord, Steam, ...), Wi-Fi, battery, Control Center and the clock.
// It reserves its strip of the screen (an app bar), so maximized windows start under it.
// Hidden while a game or video is fullscreen.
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
    public class MenuBar : Window
    {
        public IntPtr Handle { get; private set; }
        public double Dpi { get { var s = PresentationSource.FromVisual(this); return s != null ? s.CompositionTarget.TransformToDevice.M11 : App.SystemDpi; } }
        // Settings > Menu Bar "Size": Regular 30 / Compact 26 (read where it's used: menus and banners follow it)
        static bool compact = Settings.Get("bar_size", "regular") == "compact";
        static bool? testCompact;
        public static double BarHeight { get { return compact ? 26 : 30; } }
        public static MenuBar Current;
        static readonly FontFamily Icons = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
        readonly TextBlock app = new TextBlock { FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.BarInk, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 0, 1) };
        // OLED care: the bar's contents move a pixel or two every 10 minutes and dim when the mouse stays away
        DockPanel bar;
        readonly bool islands;
        FrameworkElement face; // what moves and dims: the bar, or the islands
        readonly TranslateTransform shift = new TranslateTransform();
        static readonly int[,] Shifts = { { 0, 0 }, { 2, 1 }, { -1, 1 }, { 1, -1 }, { -2, 0 }, { 0, 1 }, { 2, -1 } };
        int shiftStep;
        DateTime nearAt = DateTime.UtcNow;
        bool dimmed;
        readonly Image appIcon = new Image { Width = 16, Height = 16, Margin = new Thickness(6, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly Grid clockBox = new Grid(); // the clock, and its rolling digits for a moment when the minute changes
        readonly DateTime madeAt = DateTime.UtcNow;
        bool btWasOn, btKnown, btConnected;
        readonly TextBlock clock = Label(""), date = Label(""); // the date opens the month, the time Notification Center
        readonly Border wifi = new Border { VerticalAlignment = VerticalAlignment.Center }, sound = new Border { VerticalAlignment = VerticalAlignment.Center }, bluetooth = new Border { VerticalAlignment = VerticalAlignment.Center, Child = BarIcons.Bluetooth() };
        readonly TextBlock batteryText = Label(""), weatherText = Label("");
        StackPanel front; // the app's icon and name
        List<AppMenus.Menu> appMenus = new List<AppMenus.Menu>(); // the front app's own menus (File, Edit...): listed under its name
        Border searchItem;
        internal Border LogoItem; // (the logo menu opens under it)
        readonly Dictionary<string, Border> items = new Dictionary<string, Border>(); // the bar spot each menu opens under
        // macOS battery: outlined rounded body, level fill, small nub; a bolt while charging
        readonly Border batteryFill = new Border { CornerRadius = new CornerRadius(1.6), HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(1.5) };
        readonly TextBlock bolt = new TextBlock { Text = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 8, Foreground = Brushes.Black, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        readonly StackPanel tray = new StackPanel { Orientation = Orientation.Horizontal };
        readonly DispatcherTimer tick = new DispatcherTimer(), status = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) }, trayLater = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };
        readonly DispatcherTimer displayLater = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(350) };
        bool displayWaiting;
        readonly DispatcherTimer foregroundLater = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
        int reserved, requiredWorkTop;
        bool hooked, reservationRetried;
        IntPtr foregroundApp, observedForeground;
        int foregroundIconPixels;
        public Action OpenMore; // --shot
        public bool Off { get; private set; } // switched off in Glass's settings

        // Switched on/off in Glass's settings: the screen strip is given back too, so maximized windows use it
        public void SetOn(bool on)
        {
            Off = !on;
            if (on) { Show(); Reserve(); OnForeground(Native.GetForegroundWindow()); }
            else { Dropdown.CloseAll(); Unreserve(); Hide(); }
        }

        public MenuBar()
        {
            // Solid black like the macOS menu bar in dark mode (no glass: nothing to re-read behind it)
            WindowStyle = WindowStyle.None;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            ShowActivated = false;
            Topmost = true;
            Background = Fill; // black, or light grey in the light appearance (washed with Settings > General "Glass colour")
            // The islands layout always (a see-through window, which Windows only allows from the start); the full bar is a
            // plate of the bar's colour behind them, faded in and out (Style, Restyle): no restart to switch
            islands = true;
            UseLayoutRounding = true;
            SnapsToDevicePixels = true;
            TextOptions.SetTextFormattingMode(this, TextFormattingMode.Display); // crisp small text on the black bar
            Width = SystemParameters.PrimaryScreenWidth;
            Height = BarHeight;
            Left = 0;
            Top = 0;

            bar = new DockPanel { Height = BarHeight, LastChildFill = true, RenderTransform = shift };
            var right = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 8, 0) };
            DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
            right.Children.Add(nowBar.Capsule);
            right.Children.Add(nowBar.Side);
            right.Children.Add(tray);
            right.Children.Add(Menu("sound", sound));
            var batt = new StackPanel { Orientation = Orientation.Horizontal };
            batt.Children.Add(batteryText);
            var body = new Grid { Width = 24, Height = 12, Margin = new Thickness(6, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            body.Children.Add(new Border { CornerRadius = new CornerRadius(3.5), BorderThickness = new Thickness(1), BorderBrush = Theme.Secondary });
            body.Children.Add(batteryFill);
            body.Children.Add(bolt);
            batt.Children.Add(body);
            batt.Children.Add(new Border { Width = 1.6, Height = 4.5, Margin = new Thickness(1, 0, 0, 0), CornerRadius = new CornerRadius(0, 1, 1, 0), Background = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center });
            right.Children.Add(Menu("battery", batt));
            Motion.Live("battery_charge", () => chargingNow && IsVisible && Up && !Off, Motion.Rested(Motion.Pulse(batteryFill, true), () => 2 * Motion.Ms("battery_charge", 800), 3000)); // (one pulse, then 3 s still)
            Motion.Live("wifi_search", () => wifiShown == -2 && wifiRadio && (DateTime.UtcNow - searchingSince).TotalMinutes < 2 && IsVisible && Up && !Off, Motion.Sweep(WifiArcs));
            right.Children.Add(Menu("bt", bluetooth)); // (Bluetooth beside Wi-Fi)
            // Bluetooth: ripples (or breathes) while a device is connecting from its menu; blue while a device is connected
            var btIcon = (Grid)bluetooth.Child;
            Action<bool> ripple = Motion.Rings(btIcon, Theme.BarInk, "bt_search", 12, 0.8, 1.9, 1400, 2), breathe = Motion.Breathe(btIcon, "bt_search", 0.35, 0.9, 1300);
            Motion.Live("bt_search", () => BtConnect.Connecting && IsVisible && Up && !Off, on => { if (!on) { ripple(false); breathe(false); } else if (Motion.Style("bt_search") == 0) ripple(true); else breathe(true); });
            Bluetooth.Changed += BtConnected;
            IconColors.Changed += () => { soundShown = double.NaN; BtRestyle(); ShowWeather(); UpdateStatus(); }; // (Settings > General "Icon Colours", and a light/dark switch: Appearance.Apply)
            right.Children.Add(Menu("wifi", wifi));
            right.Children.Add(focusItem = Item(Glyph("\uE708"), () => Open("cc"), "Focus")); // (a Focus is on: the moon; Settings > Menu Bar)
            right.Children.Add(Menu("cc", Switches()));
            right.Children.Add(Menu("friday", Friday.Logo(15, Theme.BarInk))); // FRIDAY, the assistant (a skeleton for now: Friday.cs)
            right.Children.Add(Menu("weather", weatherText));
            right.Children.Add(Menu("cal", date));
            clockBox.Children.Add(clock);
            right.Children.Add(Menu("nc", clockBox)); // the time opens Notification Center
            bar.Children.Add(right);

            var logo = new Border { Width = 15, Height = 11, CornerRadius = new CornerRadius(3.5), Background = Theme.BarInk, VerticalAlignment = VerticalAlignment.Center };
            var left = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(8, 0, 0, 0) };
            left.Children.Add(LogoItem = Item(logo, () => LogoMenu.Open(), null));
            left.Children.Add(searchItem = Item(Glyph("\uE721"), () => App.Spotlight.Toggle(), "Search (Alt+Space)")); // (no need to press the Windows key)
            RenderOptions.SetBitmapScalingMode(appIcon, BitmapScalingMode.HighQuality);
            front = new StackPanel { Orientation = Orientation.Horizontal, Background = Brushes.Transparent }; // the app in front: right-click for its options
            front.Children.Add(appIcon);
            front.Children.Add(app);
            front.MouseRightButtonUp += (s, e) => { e.Handled = true; AppMenu(); };
            front.MouseLeftButtonUp += (s, e) => { e.Handled = true; AppMenu(); }; // (a click too, like the app menu on a Mac)
            left.Children.Add(front);
            left.Children.Add(menuTitles); // (Settings > Menu Bar "Left island": the app's menus beside its name)
            Privacy.Dots.Margin = new Thickness(10, 0, 0, 0);
            left.Children.Add(Privacy.Dots); // mic / camera dots on the left, near the middle
            bar.Children.Add(left);
            if (islands)
            {
                bar.Children.Clear();
                right.Children.Remove(nowBar.Capsule);
                right.Children.Remove(nowBar.Side);
                bar.Children.Add(rightIsland = Island(right, System.Windows.Controls.Dock.Right));
                right.Children.Remove(tray);
                trayIsland = Island(tray, System.Windows.Controls.Dock.Right);
                trayIsland.Margin = new Thickness(0, 0, 8, 0);
                trayIsland.Padding = new Thickness(4, 0, 4, 0);
                bar.Children.Add(trayIsland); // (tray icons on their own island)
                nowBar.Capsule.Margin = new Thickness(0);
                // The Now Bar is its own island just left of the icons (centred, it ran into them when the tray was
                // expanded); gone when there's nothing to show
                nowBar.Islands = true; // (its pills are the islands: the window is cut to each, see Shape)
                // (its pill centred on the islands' middle: 3 px down, the plates' slivers below it still inside the bar)
                var both = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Top };
                both.Children.Add(nowBar.Capsule); both.Children.Add(nowBar.Side); // (the side pills: on their own when the capsule is empty)
                nowBar.Side.VerticalAlignment = VerticalAlignment.Top;
                var middle = new Border { Background = Brushes.Transparent, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, (BarHeight - 24) / 2, 8, 0), Child = both };
                EventHandler showing = (s, e) => middle.Visibility = nowBar.Capsule.Visibility == Visibility.Visible || nowBar.Side.Visibility == Visibility.Visible ? Visibility.Visible : Visibility.Collapsed;
                var vis = System.ComponentModel.DependencyPropertyDescriptor.FromProperty(VisibilityProperty, typeof(UIElement));
                vis.AddValueChanged(nowBar.Capsule, showing); vis.AddValueChanged(nowBar.Side, showing);
                showing(null, null);
                DockPanel.SetDock(middle, System.Windows.Controls.Dock.Right);
                bar.Children.Add(middleIsland = middle);
                bar.Children.Add(leftIsland = Island(left, System.Windows.Controls.Dock.Left));
            }
            face = bar; // (moves and dims as one, for the OLED: islands included)
            // Behind the islands, the full bar's plate (faded in for Full bar, Automatic with a maximised app); over them, the
            // Minimal clock pill. The islands and plate lift away together (Collapse)
            plate = new Border { Background = Fill, Height = BarHeight, VerticalAlignment = VerticalAlignment.Top, Opacity = 0 };
            stage = new Grid { RenderTransform = lift, VerticalAlignment = VerticalAlignment.Top };
            stage.Children.Add(plate);
            stage.Children.Add(bar);
            pill = new Border { Background = Fill, Height = BarHeight - 4, CornerRadius = new CornerRadius((BarHeight - 4) / 2), Padding = new Thickness(11, 0, 11, 0), Margin = new Thickness(0, 0, 6, 0),
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Child = pillClock, Opacity = 0, Visibility = Visibility.Collapsed, Cursor = Cursors.Hand };
            pill.MouseLeftButtonUp += (s, e) => { e.Handled = true; revealed = true; edgeNear = DateTime.UtcNow; Collapse(false, true); }; // (a click on the pill: the whole bar)
            System.Windows.Documents.Typography.SetNumeralAlignment(pillClock, FontNumeralAlignment.Tabular);
            var root = new Grid { VerticalAlignment = VerticalAlignment.Top, Height = BarHeight };
            root.Children.Add(stage);
            root.Children.Add(pill);
            Content = root;
            notesSeen = Notify.Current.Count;
            Notify.Changed += () => Dispatcher.BeginInvoke(new Action(NotePulse)); // (a new notification: the clock pulses)
            PreviewMouseLeftButtonDown += (s, e) => { if (!nowBar.Capsule.IsMouseOver) nowBar.CloseCard(); }; // a click elsewhere on the bar closes the Now Bar card

            tick.Tick += (s, e) => UpdateClock();
            status.Tick += (s, e) => UpdateStatus(); // (fullscreen is re-checked every second in Dim())
            trayLater.Tick += (s, e) => { if (!trayTesting) { trayLater.Stop(); BuildTray(); } };
            TrayService.Changed += () => { if (!trayLater.IsEnabled) trayLater.Start(); };
            foregroundLater.Tick += (s, e) => { foregroundLater.Stop(); OnForeground(Native.GetForegroundWindow()); };
            Events.Raised += (ev, h) =>
            {
                if (ev == Native.EVENT_SYSTEM_FOREGROUND) OnForeground(Native.GetForegroundWindow());
                else if (ev == Native.EVENT_OBJECT_SHOW && FromTrayClick(h)) BelowBar(h);
                else if (ev == Native.EVENT_OBJECT_SHOW && Native.ClassOf(h) == "WinUIDesktopWin32WindowClass")
                    Dispatcher.BeginInvoke(new Action(ReRaise), System.Windows.Threading.DispatcherPriority.Background);
                // a window closing left nothing in front (an overlay's notification): the game gets the front back at once, not on the next timer tick
                else if ((ev == Native.EVENT_OBJECT_HIDE || ev == Native.EVENT_OBJECT_DESTROY) && Native.GetForegroundWindow() == IntPtr.Zero) Glass.Focus.Fullscreen();
                else if (ev == Native.EVENT_OBJECT_LOCATIONCHANGE && h == observedForeground && !foregroundLater.IsEnabled)
                    foregroundLater.Start();
            };
            Radios.Changed += UpdateStatus;
            // The icons change the moment something does: volume (Windows calls back), network, plug/unplug; the 5 s
            // status check covers the rest (Wi-Fi signal, battery level)
            Volume.Changed += () => ShowSound(Volume.Muted ? 0 : Volume.Notified); // (only the speaker: the full status refresh ran ~100x/s while a volume key was held)
            global::Windows.Networking.Connectivity.NetworkInformation.NetworkStatusChanged += s => Dispatcher.BeginInvoke(new Action(UpdateStatus));
            Microsoft.Win32.SystemEvents.PowerModeChanged += (s, e) => Dispatcher.BeginInvoke(new Action(UpdateStatus));
            // A GPU switch can send several display and DPI messages before the monitor settles.
            // A game changing the resolution: the bar is redone once the game is left, not under it (the appbar re-registering blinked it)
            displayLater.Tick += (s, e) => { displayLater.Stop(); if (Glass.Focus.Fullscreen()) displayWaiting = true; else RefreshDisplay(); };
            Microsoft.Win32.SystemEvents.DisplaySettingsChanged += (s, e) => Dispatcher.BeginInvoke(new Action(QueueDisplayRefresh));
            Radios.Load();
            Loaded += (s, e) =>
            {
                ApplyColour(false); // (not a GlassWindow: in the default dark look nothing else colours the bar at start, so a saved Ocean stayed black)
                UpdateClock();
                UpdateStatus();
                status.Start();
                var drift = new DispatcherTimer { Interval = TimeSpan.FromMinutes(10) };
                drift.Tick += (s2, e2) =>
                {
                    shiftStep = (shiftStep + 1) % Shifts.GetLength(0);
                    shift.X = Shifts[shiftStep, 0];
                    shift.Y = Shifts[shiftStep, 1];
                    if (islands) Shape(); // (a transform: no layout pass re-cuts the islands)
                };
                drift.Start();
                var idle = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
                idle.Tick += (s2, e2) => Dim();
                idle.Start();
                BuildTray();
                OnForeground(Native.GetForegroundWindow());
                if (!App.ShotMode) Reserve(); else RefreshDisplay();
                var weatherTick = new DispatcherTimer { Interval = TimeSpan.FromMinutes(30) };
                weatherTick.Tick += (s2, e2) => RefreshWeather(true);
                weatherTick.Start();
                Options();
            };
        }

        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            Handle = new WindowInteropHelper(this).Handle;
            Native.ToolStyle(Handle, true, false); // never takes focus, not in Alt+Tab
            Native.NoTransitions(Handle);
            // Files dropped on the bar go on the Now Bar's shelf (the old-style file drop gets through to admin Glass)
            Native.RevokeDragDrop(Handle);
            Native.DragAcceptFiles(Handle, true);
            foreach (int m in new[] { 0x233, 0x49, 0x4A }) Native.ChangeWindowMessageFilterEx(Handle, m, 1, IntPtr.Zero); // WM_DROPFILES, WM_COPYGLOBALDATA, WM_COPYDATA
            HwndSource.FromHwnd(Handle).AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool done) =>
            {
                if (msg == 0x007E || msg == 0x02E0) QueueDisplayRefresh(); // WM_DISPLAYCHANGE / WM_DPICHANGED
                if (msg != 0x233) return IntPtr.Zero;
                var files = new List<string>();
                int n = Native.DragQueryFile(w, -1, null, 0);
                for (int i = 0; i < n; i++) { var sb = new System.Text.StringBuilder(1024); Native.DragQueryFile(w, i, sb, sb.Capacity); files.Add(sb.ToString()); }
                Native.DragFinish(w);
                done = true;
                if (files.Count > 0) nowBar.Drop(files);
                return IntPtr.Zero;
            });
            Spectrum.WatchScreen(Handle); // the visualizer stops while the screen is off
            if (islands)
            {
                // Smooth island edges: the window itself is see-through where nothing is drawn (DWM blends WPF's soft pill
                // edges with the wallpaper, on the GPU; not a layered window, which went through the CPU). The region,
                // a little bigger than each pill, then only decides where clicks land: its hard steps fall on clear pixels.
                Background = Brushes.Transparent;
                SeeThrough.Compose(Handle);
                LayoutUpdated += (s2, e2) => Shape(); IsVisibleChanged += (s2, e2) => { shaped = null; Shape(); }; // islands follow their pills as they grow, shift and hide
            }
            if (!App.ShotMode) WatchDrag();
        }

        // Islands: the window is cut to the shape of its pills (a window region), so the gaps aren't part of it at all:
        // the wallpaper shows and clicks go through, while the bar stays an ordinary GPU-drawn window. (A see-through
        // layered window did the same but was copied through the CPU on every frame: hovers, menus and the music bars
        // lagged.) The pills' edges are smoothed by DWM's see-through drawing (OnSourceInitialized).
        Border leftIsland, middleIsland, rightIsland, trayIsland;
        string shaped;
        [System.Runtime.InteropServices.DllImport("gdi32.dll")] static extern IntPtr CreateRoundRectRgn(int l, int t, int r, int b, int w, int h);
        [System.Runtime.InteropServices.DllImport("gdi32.dll")] static extern int CombineRgn(IntPtr dest, IntPtr a, IntPtr b, int mode);

        void Shape()
        {
            if (Handle == IntPtr.Zero || leftIsland == null || !IsVisible) return;
            double dpi = Dpi;
            var rects = new List<Int32Rect>();
            var square = new List<bool>();
            Action<FrameworkElement> add = e =>
            {
                square.Add(e == plate);
                // where it is drawn: the parent's transforms (the OLED shift) and its own (a pill's bounce, the small pill sliding
                // out) both count; Reshape re-cuts every frame while they move
                Rect r = e.TransformToVisual(this).TransformBounds(new Rect(0, 0, e.ActualWidth, e.ActualHeight));
                rects.Add(new Int32Rect((int)Math.Round(r.X * dpi), (int)Math.Round(r.Y * dpi), (int)Math.Round(r.Width * dpi), (int)Math.Round(r.Height * dpi)));
            };
            if (plateShown) add(plate); // (the full bar: the whole strip)
            if (pill.Visibility == Visibility.Visible) add(pill);
            foreach (Border b in new[] { leftIsland, middleIsland, trayIsland, rightIsland })
            {
                if (!b.IsVisible || b.ActualWidth <= 0 || (b == trayIsland && tray.Children.Count == 0)) continue; // (no tray icons yet: no blob)
                if (b == middleIsland) { foreach (FrameworkElement e in nowBar.IslandParts()) if (e.ActualWidth > 0) add(e); continue; } // the Now Bar: each of its pills is an island of its own
                add(b);
            }
            string key = string.Join(";", rects.Select(r => r.X + "," + r.Y + "," + r.Width + "," + r.Height));
            if (key == shaped) return; // (LayoutUpdated fires often; only a real change re-cuts the window)
            shaped = key;
            IntPtr all = Native.CreateRectRgn(0, 0, 0, 0);
            for (int i = 0; i < rects.Count; i++)
            {
                Int32Rect r = rects[i];
                const int o = 2; // (2 px outside the pill: its anti-aliased edge is inside the window, drawn see-through)
                IntPtr one = square[i] ? Native.CreateRectRgn(r.X, r.Y, r.X + r.Width, r.Y + r.Height) : CreateRoundRectRgn(r.X - o, r.Y - o, r.X + r.Width + 1 + o, r.Y + r.Height + 1 + o, r.Height + 2 * o, r.Height + 2 * o);
                CombineRgn(all, all, one, 2); // RGN_OR
                Native.DeleteObject(one);
            }
            Native.SetWindowRgn(Handle, all, true); // (Windows owns the region from here)
        }

        // Re-cut the islands every frame for a while (the Now Bar's pills bounce, slide and shrink by render transforms,
        // which run no layout pass)
        DateTime reshapeUntil; bool reshaping;
        public void Reshape(int ms)
        {
            DateTime until = DateTime.UtcNow.AddMilliseconds(ms);
            if (until > reshapeUntil) reshapeUntil = until;
            if (reshaping) return;
            reshaping = true;
            CompositionTarget.Rendering += ReshapeFrame;
        }

        void ReshapeFrame(object s, EventArgs e)
        {
            Shape();
            if (DateTime.UtcNow < reshapeUntil && IsVisible) return;
            reshaping = false;
            CompositionTarget.Rendering -= ReshapeFrame;
        }

        // The bar's own fill: Theme.Bar's colour, washed with the glass colour (Theme.Bar itself is shared with the HUD and
        // banners, so it stays as it is). Follows the light/dark switch through GlassWindow.Recolour
        static readonly SolidColorBrush Fill = new SolidColorBrush(Theme.Bar.Color);
        public void ApplyColour(bool glide)
        {
            Color to = BarColour(), from = Fill.Color;
            Fill.BeginAnimation(SolidColorBrush.ColorProperty, null);
            Fill.Color = to;
            if (glide && from != to && Motion.Rich("glass_colour"))
                Fill.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(from, to, TimeSpan.FromMilliseconds(Motion.Ms("glass_colour", 250))) { FillBehavior = FillBehavior.Stop });
        }

        // Settings > Menu Bar "Colour": dark glass (the bar's own colour), your Glass colour (as before), or the wallpaper's
        public static Color BarColour()
        {
            string mode = Settings.Get("bar_colour", "glass");
            Color? tint = mode == "dark" ? (Color?)null : mode == "wallpaper" ? GlassColours.WallpaperColour() : GlassColours.For("bar", null);
            return GlassColours.Mix(Theme.Bar.Color, tint);
        }

        // One floating pill of the islands look
        static Border Island(StackPanel content, System.Windows.Controls.Dock side)
        {
            bool l = side == System.Windows.Controls.Dock.Left;
            var b = new Border
            {
                Background = Fill, CornerRadius = new CornerRadius((BarHeight - 4) / 2), Height = BarHeight - 4, VerticalAlignment = VerticalAlignment.Center, Child = content,
                Padding = l ? new Thickness(0, 0, 10, 0) : new Thickness(4, 0, 0, 0), Margin = l ? new Thickness(6, 0, 0, 0) : new Thickness(0, 0, 6, 0),
                HorizontalAlignment = l ? HorizontalAlignment.Left : HorizontalAlignment.Right
            };
            DockPanel.SetDock(b, side);
            return b;
        }

        // Right-click the app name: what the taskbar's menu offered, for the app in front
        void AppMenu()
        {
            IntPtr h = foregroundApp;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid), name = app.Text;
            // A Store app's window belongs to ApplicationFrameHost: act on the app inside (as the window list does), not the host
            AppWindow me = h == IntPtr.Zero ? null : Glass.Windows.List().FirstOrDefault(w => w.Handle == h);
            if (me != null && me.Exe != null) { exe = me.Exe; pid = me.Pid; }
            if (h == IntPtr.Zero || exe == null || exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase) && Native.ClassOf(h) != "CabinetWClass") return;
            var wins = Glass.Windows.List().Where(w => string.Equals(w.Exe, exe, StringComparison.OrdinalIgnoreCase)).ToList();
            string version = null;
            try { var vi = System.Diagnostics.FileVersionInfo.GetVersionInfo(exe); version = vi.ProductVersion ?? vi.FileVersion; } catch { }
            string aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid);
            AppEntry entry = Catalog.Find(exe, aumid);
            bool shell = exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase);
            // Round 5 (owner approved): the app's own card. Its icon, name and "2 windows · 410 MB"; live pictures of its
            // windows; its menus (and a search through them); the window commands; Recent from its jump list, Open at Login;
            // Hide and Quit at the end
            var rows = new List<GlassMenu.Row> { GlassMenu.Row.App(Glass.Icons.Get(exe, 64) ?? appIcon.Source, name, wins) };
            if (wins.Count > 1) rows.Add(GlassMenu.Row.Pictures(wins.Select(w => w.Handle), w => Glass.Windows.Activate(w)));
            rows.Add(new GlassMenu.Row("About " + name, new List<GlassMenu.Row>
            {
                new GlassMenu.Row(version != null ? "Version " + version : "No version info", () => { }),
                new GlassMenu.Row(System.IO.Path.GetFileName(exe), () => { }),
            }));
            // Most apps open their settings with Ctrl+comma (Chrome, Edge, VS Code, Slack, Discord, Spotify...)
            rows.Add(new GlassMenu.Row("Settings…", () => Dispatcher.BeginInvoke(new Action(() => { Native.SetForegroundWindow(h); Keys(0x11, 0xBC); }), System.Windows.Threading.DispatcherPriority.Background)));
            var menus = AppMenuRows();
            if (menus.Count > 0)
            {
                rows.Add(GlassMenu.Row.Line);
                rows.AddRange(menus);
                var found = appMenus;
                rows.Add(new GlassMenu.Row("Search Menus…", () => AppMenus.AskSearch(found)));
            }
            rows.Add(GlassMenu.Row.Line);
            rows.Add(new GlassMenu.Row("New Window", () => { AppEntry a = Catalog.Find(exe, aumid); if (a != null && a.Id != a.Exe) Catalog.Launch(a); else Catalog.Open(exe); })); // (Store apps by their id)
            rows.Add(new GlassMenu.Row("Minimize", () => Native.ShowWindow(h, 6)));
            rows.Add(new GlassMenu.Row("Zoom", () => Native.ShowWindow(h, Native.IsZoomed(h) ? 9 : 3))); // (restore / maximize)
            rows.Add(new GlassMenu.Row("Close Window", () => Glass.Windows.Close(h)));
            rows.Add(GlassMenu.Row.Line);
            string appId = JumpLists.AppId(aumid, entry != null ? entry.Id : null, exe);
            List<JumpItem> jump = appId != null ? JumpLists.Get(appId, exe, 100) : null; // (100 ms at most: read again in the background for next time)
            var recent = (jump ?? new List<JumpItem>()).Where(j => !j.Task).Take(10).Select(j => { JumpItem item = j; return new GlassMenu.Row(Dock.Short(j.Name), () => JumpLists.Run(item)) { Icon = j.Icon }; }).ToList();
            if (recent.Count > 0) rows.Add(new GlassMenu.Row("Recent", recent));
            string login = entry != null ? DesktopMenu.LoginShortcut(entry.Name) : null;
            if (login != null && !shell && !string.IsNullOrEmpty(entry.Parsing))
            {
                bool on = System.IO.File.Exists(login);
                rows.Add(new GlassMenu.Row("Open at Login" + (on ? "\t✓" : ""), () => DesktopMenu.OpenAtLogin(entry.Parsing, entry.Name, !on)));
            }
            rows.Add(new GlassMenu.Row("Show in File Explorer", () => { try { System.Diagnostics.Process.Start("explorer.exe", "/select,\"" + exe + "\""); } catch (Exception ex) { Log.Write(ex); } })); // (Explorer hands it to your own Explorer)
            rows.Add(GlassMenu.Row.Line);
            rows.Add(GlassMenu.Row.Buttons(new[]
            {
                new GlassMenu.Row("Hide", () => { foreach (AppWindow w in wins) Glass.Windows.Minimize(w.Handle); }),
                new GlassMenu.Row(wins.Count > 1 ? "Quit (" + wins.Count + ")" : "Quit", () => { foreach (AppWindow w in wins) Glass.Windows.Close(w.Handle); }) { Danger = true }, // (each window asked to close: the app saves or asks)
            }));
            if (!shell) rows.Add(new GlassMenu.Row("Force Quit " + name, () => LogoMenu.Kill(exe)) { Danger = true }); // (killing Explorer takes the whole shell down)
            Point p = front.PointToScreen(new Point(0, front.ActualHeight)); // (dropped down from the name, like a menu)
            GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi + 4), false, true);
        }

        static TextBlock Label(string s) { return new TextBlock { Text = s, FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.BarInk, VerticalAlignment = VerticalAlignment.Center }; }
        static TextBlock Glyph(string s) { return new TextBlock { Text = s, FontFamily = Icons, FontSize = 14, Foreground = Theme.BarInk, VerticalAlignment = VerticalAlignment.Center }; }

        // A clickable spot on the bar with a soft rounded highlight on hover
        static Border Item(UIElement content, Action click, string tip)
        {
            var b = new Border { Padding = new Thickness(8, 0, 8, 0), Margin = new Thickness(1, 3, 1, 3), CornerRadius = new CornerRadius(6), Background = Brushes.Transparent, Child = content, ToolTip = tip };
            Theme.Hover(b, Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) => { try { click(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
            return b;
        }

        // A bar icon that opens its own menu
        Border Menu(string which, UIElement content)
        {
            Border b = Item(content, () => Open(which), null);
            items[which] = b;
            return b;
        }

        // Opens (or closes) one of the bar's menus under its icon
        public void Open(string which)
        {
            Border at;
            items.TryGetValue(which, out at);
            switch (which)
            {
                case "wifi": Dropdown.Toggle(which, at, 300, StatusMenus.WiFi); break;
                case "bt": Dropdown.Toggle(which, at, 280, StatusMenus.Bluetooth); break;
                case "battery": Dropdown.Toggle(which, at, 280, StatusMenus.Battery); break; // (it shows the power mode too, with Change)
                case "sound": Dropdown.Toggle(which, at, 300, StatusMenus.Sound); break;
                case "cc": ControlCenter.OpenFrom(RightIslandRect()); break; // (grows out of the right island, shrinks back into it)
                case "nc": Dropdown.Toggle(which, at, 380, Notify.Center); break;
                case "cal": Dropdown.Toggle(which, at, 300, MonthMenu.Fill); break;
                case "weather": RefreshWeather(true); break;
                case "friday": if (!Friday.Summon()) Dropdown.Toggle(which, at, 300, Friday.Fill); break;
            }
        }

        // The Control Center symbol: two little switches
        static FrameworkElement Switches()
        {
            var c = new Canvas { Width = 16, Height = 13, VerticalAlignment = VerticalAlignment.Center };
            for (int i = 0; i < 2; i++)
            {
                var pill = new Rectangle { Width = 16, Height = 5.5, RadiusX = 2.75, RadiusY = 2.75, Stroke = Theme.BarInk, StrokeThickness = 1.2 };
                Canvas.SetTop(pill, i * 7);
                c.Children.Add(pill);
                var knob = new Ellipse { Width = 5.5, Height = 5.5, Fill = Theme.BarInk };
                Canvas.SetTop(knob, i * 7);
                Canvas.SetLeft(knob, i == 0 ? 10.5 : 0);
                c.Children.Add(knob);
            }
            return c;
        }

        // Presses a key combination, e.g. Keys(0x5B, 0x4E) = Win+N
        public static void Keys(params byte[] keys)
        {
            foreach (byte k in keys) Native.keybd_event(k, 0, 0, UIntPtr.Zero);
            for (int i = keys.Length - 1; i >= 0; i--) Native.keybd_event(keys[i], 0, 2, UIntPtr.Zero);
        }

        void UpdateClock()
        {
            DateTime now = DateTime.Now;
            bool secs = Settings.On("clock_seconds", false);
            date.Text = now.ToString(ClockStyle == "day" ? "ddd" : "ddd d MMM", CultureInfo.CurrentCulture);
            string was = clock.Text, text = ClockText(now, secs, CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.StartsWith("H"));
            clock.Text = text;
            pillClock.Text = ClockText(now, false, CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.StartsWith("H"));
            if (was.Length > 0 && was != text && !secs && IsVisible && Motion.Rich("clock")) ClockChange(was, text);
            // once a minute on the minute; with seconds, on each second
            tick.Interval = secs ? TimeSpan.FromMilliseconds(1000 - now.Millisecond + 20) : TimeSpan.FromSeconds(60 - now.Second + 0.2);
            tick.Start();
        }

        // Minute change: only the digits that changed roll up and out, the new ones come up from below (420 ms); 2nd: a soft blink
        void ClockChange(string was, string text)
        {
            if (Motion.Style("clock") == 1) { Motion.Dip(clockBox, "clock", 0.3, 400); return; }
            int a = 0, b = 0;
            while (a < was.Length && a < text.Length && was[a] == text[a]) a++;
            while (b < was.Length - a && b < text.Length - a && was[was.Length - 1 - b] == text[text.Length - 1 - b]) b++;
            Func<string, TextBlock> piece = t =>
            {
                var x = new TextBlock { Text = t, FontFamily = clock.FontFamily, FontSize = clock.FontSize, FontWeight = clock.FontWeight, Foreground = clock.Foreground, VerticalAlignment = VerticalAlignment.Center };
                System.Windows.Documents.Typography.SetNumeralAlignment(x, System.Windows.Documents.Typography.GetNumeralAlignment(clock));
                return x;
            };
            TextBlock old = piece(was.Substring(a, was.Length - a - b)), neu = piece(text.Substring(a, text.Length - a - b));
            var mid = new Grid { ClipToBounds = true };
            mid.Children.Add(old); mid.Children.Add(neu);
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = clock.Margin, VerticalAlignment = clock.VerticalAlignment, IsHitTestVisible = false, Opacity = clock.Opacity };
            row.Children.Add(piece(text.Substring(0, a))); row.Children.Add(mid); row.Children.Add(piece(text.Substring(text.Length - b)));
            double h = Math.Max(10, clock.ActualHeight);
            var up = new TranslateTransform(); var fromBelow = new TranslateTransform(0, h);
            old.RenderTransform = up; neu.RenderTransform = fromBelow;
            clock.Visibility = Visibility.Hidden;
            clockBox.Children.Add(row);
            var d = TimeSpan.FromMilliseconds(Motion.Ms("clock", 420));
            var come = new DoubleAnimation(h, 0, d) { EasingFunction = Motion.Standard };
            come.Completed += (s, e) => { clockBox.Children.Remove(row); clock.Visibility = Visibility.Visible; };
            up.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, -h, d) { EasingFunction = Motion.Standard });
            fromBelow.BeginAnimation(TranslateTransform.YProperty, come);
        }

        // A paired device connected / all disconnected: the icon turns blue (pop, or one ripple) / back to the ink
        static Color BtBlue { get { return Theme.Light ? Color.FromRgb(10, 100, 220) : Color.FromRgb(76, 154, 255); } } // (deeper on the light bar, to read)

        // The Bluetooth glyph's colour as it stands (no pop, no new Bluetooth query: an icon-colour or light/dark change)
        void BtRestyle()
        {
            var path = ((Grid)bluetooth.Child).Children.OfType<Path>().FirstOrDefault();
            if (path != null) path.Stroke = btConnected && IconColors.On("bluetooth") ? new SolidColorBrush(BtBlue) : Theme.BarInk;
        }

        void BtConnected()
        {
            bool now = Bluetooth.Paired().Any(p => p.Item4);
            if (now == btConnected) return;
            btConnected = now;
            var icon = (Grid)bluetooth.Child;
            var path = icon.Children.OfType<Path>().FirstOrDefault();
            if (path == null) return;
            if (!now || !IconColors.On("bluetooth")) { path.Stroke = Theme.BarInk; return; }
            var blue = new SolidColorBrush(((SolidColorBrush)Theme.BarInk).Color);
            path.Stroke = blue;
            Color to = BtBlue;
            bool show = (DateTime.UtcNow - madeAt).TotalSeconds > 8 && IsVisible; // (what's connected at start isn't a change)
            if (!show) { blue.Color = to; return; }
            int style = Motion.Style("bt_connected");
            Motion.Tint(blue, to, "bt_connected", style == 0 ? 100 : 150);
            if (!Motion.Rich("bt_connected")) return;
            if (style == 0) Motion.Swell(icon, "bt_connected", 450, 1, 1.4, 1);
            else Motion.RingOnce(icon, blue, "bt_connected", 12, 0.8, 2, 700);
        }

        // Settings > Menu Bar "Clock": "Sat 12 Dec 9:41" (full) / "Sat 9:41" (day) / "9:41" (time); the old date switch off = time
        static string ClockStyle { get { return Settings.Get("bar_clock", Settings.On("clock_date", true) ? "full" : "time"); } }

        public static string ClockText(DateTime now, bool seconds, bool h24)
        {
            return now.ToString(h24 ? (seconds ? "HH:mm:ss" : "HH:mm") : (seconds ? "h:mm:ss tt" : "h:mm tt"), CultureInfo.CurrentCulture);
        }

        // ---------------------------------------------------------- the options in Glass Settings › Menu Bar

        // Which icons show, the clock, battery %, weather, the app's menus and auto-hide: applied at once when switched
        public void Options()
        {
            foreach (string k in new[] { "sound", "battery", "bt", "wifi", "cc", "friday" })
            {
                Border b;
                if (items.TryGetValue(k, out b)) b.Visibility = Settings.On("bar_" + k, true) && (k != "friday" || Friday.On) ? Visibility.Visible : Visibility.Collapsed;
            }
            items["cal"].Visibility = ClockStyle != "time" ? Visibility.Visible : Visibility.Collapsed;
            items["weather"].Visibility = Settings.On("bar_weather", false) && Settings.Get("weather_city", "").Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            searchItem.Visibility = Settings.On("bar_search", true) ? Visibility.Visible : Visibility.Collapsed;

            System.Windows.Documents.Typography.SetNumeralAlignment(clock, FontNumeralAlignment.Tabular); // (seconds: the digits don't jiggle the bar)
            UpdateClock();
            RefreshWeather(false);
            ShowAppMenus(foregroundApp, foregroundApp == IntPtr.Zero ? null : AppExe(foregroundApp));
            AutoHide(Settings.On("bar_autohide", false));
            ApplySize();
            ApplyColour(true);
            UpdateStatus(); // (battery text, the Focus moon)
            Restyle(observedForeground, true);
            if (islands) Dispatcher.BeginInvoke(new Action(Shape), System.Windows.Threading.DispatcherPriority.Loaded); // (the islands' sizes changed)
        }

        static string AppExe(IntPtr h) { int pid; Native.GetWindowThreadProcessId(h, out pid); return Native.ProcessPath(pid); }

        // Weather next to the date: the widget's last report if it's fresh, else read here every 30 minutes
        bool weatherReading;
        void RefreshWeather(bool force)
        {
            if (!Settings.On("bar_weather", false)) return;
            if (Settings.Get("weather_city", "").Length == 0) { weatherText.Text = ""; return; }
            if (!force && Weather.Last != null && (DateTime.UtcNow - Weather.LastAt).TotalMinutes < 30) { ShowWeather(); return; }
            if (weatherReading) return;
            weatherReading = true;
            double lat = Settings.Num("weather_lat", 0), lon = Settings.Num("weather_lon", 0);
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                Weather.Report r = null;
                try { r = Weather.Fetch(lat, lon); } catch (Exception e) { Log.Write("bar weather: " + e.GetType().Name); }
                Dispatcher.BeginInvoke(new Action(() => { weatherReading = false; if (r != null) Weather.Keep(r); ShowWeather(); }));
            });
        }

        // The sun, cloud or rain, in its own colour (Settings > General "Icon Colours"), then the temperature
        void ShowWeather()
        {
            weatherText.Inlines.Clear();
            if (Weather.Last == null) return;
            var sym = new System.Windows.Documents.Run(Weather.Symbol(Weather.Last.Code));
            Color? c = IconColors.On("weather_bar") ? IconColors.Weather(Weather.Last.Code) : null;
            if (c.HasValue) sym.Foreground = IconColors.Brush(c.Value);
            weatherText.Inlines.Add(sym);
            weatherText.Inlines.Add(new System.Windows.Documents.Run(" " + Weather.Last.Temp + "\u00B0"));
        }

        // The front app's own menus beside its name (AppMenus: real menus, ready-made ones, Window, Help)
        int menusFor;
        void ShowAppMenus(IntPtr h, string exe)
        {
            int ask = ++menusFor;
            appMenus = new List<AppMenus.Menu>();
            menuTitles.Children.Clear();
            if (!Settings.On("app_menus", true) || h == IntPtr.Zero || exe == null) return;
            List<AppMenus.Menu> got = null;
            try { got = AppMenus.For(h, exe, later => { if (ask == menusFor) FillAppMenus(later); }); }
            catch (Exception e) { Log.Write(e); }
            if (got != null) FillAppMenus(got);
        }

        // Settings > Menu Bar "Left island": logo, name and the app's menus (each opens under its title) / logo and name
        void FillAppMenus(List<AppMenus.Menu> menus)
        {
            appMenus = menus;
            menuTitles.Children.Clear();
            if (Settings.Get("bar_left", "name") != "menus") return;
            foreach (AppMenus.Menu m in menus)
            {
                AppMenus.Menu menu = m;
                Border at = null;
                at = Item(Label(m.Title), () => OpenAppMenu(menu, at), null);
                menuTitles.Children.Add(at);
            }
            if (IsVisible && !Theme.ReduceMotion) menuTitles.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)));
        }

        void OpenAppMenu(AppMenus.Menu m, Border at)
        {
            if (m.Open != null) { m.Open(); return; }
            List<GlassMenu.Row> rows = null;
            try { rows = m.Rows != null ? m.Rows() : null; } catch (Exception e) { Log.Write(e); }
            if (rows == null || rows.Count == 0) return;
            Point p = at.PointToScreen(new Point(0, at.ActualHeight));
            GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi + 4), false, true);
        }

        // The app's menus as the first rows of its name's menu: File ›, Edit ›... (read now, so they're current)
        List<GlassMenu.Row> AppMenuRows()
        {
            var rows = new List<GlassMenu.Row>();
            foreach (AppMenus.Menu m in appMenus)
            {
                if (m.Open != null) { rows.Add(new GlassMenu.Row(m.Title, m.Open)); continue; } // (the app's own menu opens)
                List<GlassMenu.Row> sub = null;
                try { sub = m.Rows != null ? m.Rows() : null; } catch (Exception e) { Log.Write(e); }
                if (sub != null && sub.Count > 0) rows.Add(new GlassMenu.Row(m.Title, sub));
            }
            if (rows.Count > 0) rows.Add(GlassMenu.Row.Line);
            return rows;
        }

        // Auto-hide (macOS): the bar slides up out of sight and back when the mouse touches the top edge. The screen
        // strip is given back meanwhile, so maximized windows use it. Never comes down over a fullscreen app.
        DispatcherTimer hideWatch;
        bool barUp = true;
        DateTime nearTop;
        void AutoHide(bool on)
        {
            if (on)
            {
                Unreserve();
                if (hideWatch == null) { hideWatch = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) }; hideWatch.Tick += (s, e) => HideWatch(); }
                nearTop = DateTime.UtcNow;
                hideWatch.Start();
            }
            else
            {
                if (hideWatch != null) hideWatch.Stop();
                Slide(true);
                if (!Off && !App.ShotMode && IsLoaded && reserved == 0) Reserve();
            }
        }

        void HideWatch()
        {
            var want = TimeSpan.FromMilliseconds(Spectrum.ScreenIsOn ? 100 : 1000);
            if (hideWatch.Interval != want) hideWatch.Interval = want;
            if (Off || !IsVisible || !Spectrum.ScreenIsOn) return;
            POINT p; Native.GetCursorPos(out p);
            DateTime now = DateTime.UtcNow;
            bool busy = Dropdown.IsOpen || GlassMenu.IsOpen || nowBar.CardOpen || IsMouseOver;
            if (p.Y <= 1 && !Native.FullscreenInFront()) { Slide(true); nearTop = now; }
            else if (busy || (barUp && p.Y <= BarHeight * Dpi + 6)) nearTop = now;
            else if (barUp && (now - nearTop).TotalSeconds > 0.6) Slide(false);
        }

        void Slide(bool up)
        {
            if (barUp == up) return;
            barUp = up;
            double to = up ? 0 : -BarHeight - 2;
            var a = new DoubleAnimation(to, TimeSpan.FromMilliseconds(up ? 160 : 220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
            a.Completed += (s, e) => { if (barUp == up) { BeginAnimation(TopProperty, null); Top = to; } }; // (let go: other code can place it again)
            BeginAnimation(TopProperty, a);
            Motion.Recheck(); // (auto-hidden: the live loops on the bar stop; back: they go on)
        }

        public bool Up { get { return barUp && !collapsedNow; } } // (auto-hidden or lifted away: Top moves / islands hidden, IsVisible stays true)

        bool netReading;
        int wifiShown = int.MinValue;
        double soundShown = double.NaN;

        bool chargingNow, wifiRadio;
        DateTime searchingSince = DateTime.MinValue, wavesAt;

        // The Wi-Fi icon's arcs, inner first (BarIcons.Wifi: outer, middle, inner, dot)
        UIElement[] WifiArcs()
        {
            var g = wifi.Child as Panel;
            return g != null && g.Children.Count >= 4 ? new[] { g.Children[2], g.Children[1], g.Children[0] } : new UIElement[0];
        }

        // The speaker: a volume step makes its waves step in (not again within their 3 steps, so a held key isn't a flicker)
        void ShowSound(double vol)
        {
            bool first = double.IsNaN(soundShown);
            soundShown = vol;
            sound.Child = BarIcons.Speaker(vol);
            if (vol < 0.01 && IconColors.On("sound")) ((Path)((Panel)sound.Child).Children[1]).Stroke = IconColors.Brush(IconColors.Red); // (the cross)
            if (first || (DateTime.UtcNow - wavesAt).TotalMilliseconds < Motion.Ms("volume", 480)) return;
            wavesAt = DateTime.UtcNow;
            Motion.Waves(sound.Child as Panel);
        }

        // The battery's colour (StatusMenus.BatteryColor; null = the bar's ink), crossfading in 250 ms (Settings > Animations
        // "Battery colour"; at once on battery-simple or in a game). Ends on the shared brush, so the ink follows the theme.
        void FillColor(Color? state)
        {
            Brush target = state.HasValue ? new SolidColorBrush(state.Value) : Theme.BarInk;
            Color to = ((SolidColorBrush)target).Color;
            var now = batteryFill.Background as SolidColorBrush;
            if (now != null && now.Color == to && !now.HasAnimatedProperties)
            {
                if (!state.HasValue && now != Theme.BarInk) batteryFill.Background = Theme.BarInk;
                return;
            }
            if (now == null || !Motion.Rich("battery_color")) { batteryFill.Background = target; return; }
            var fade = new SolidColorBrush(now.Color);
            var a = new ColorAnimation(to, TimeSpan.FromMilliseconds(Motion.Ms("battery_color", Motion.Gentle))) { EasingFunction = Motion.Standard };
            a.Completed += (s, e) => { if (batteryFill.Background == fade) batteryFill.Background = target; };
            batteryFill.Background = fade;
            fade.BeginAnimation(SolidColorBrush.ColorProperty, a);
        }

        void UpdateStatus()
        {
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            int pct = (int)Math.Round(ps.BatteryLifePercent * 100);
            bool charging = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            batteryText.Text = pct + "%";
            // Settings > Menu Bar "Battery": icon and % / icon only / % only when low (under 20%, not charging)
            string pctMode = Settings.Get("bar_battery_text", Settings.On("battery_pct", true) ? "both" : "icon");
            batteryText.Visibility = pctMode == "both" || pctMode == "low" && pct < 20 && !charging ? Visibility.Visible : Visibility.Collapsed;
            focusItem.Visibility = Settings.On("bar_focus", true) && Glass.Focus.Mode != "" ? Visibility.Visible : Visibility.Collapsed;
            batteryFill.Width = Math.Max(2, 19 * Math.Min(100, pct) / 100.0);
            bolt.Visibility = charging ? Visibility.Visible : Visibility.Collapsed;
            bolt.Foreground = pct >= 55 ? Brushes.Black : Theme.BarInk; // (below ~55% the fill doesn't reach the middle: a black bolt vanished)
            // The network through WinRT can take tens of ms: off the UI thread (it hitched the dock's magnification every 5 s)
            if (!netReading)
            {
                netReading = true;
                System.Threading.ThreadPool.QueueUserWorkItem(_ =>
                {
                    int bars;
                    string net = Net.Name(out bars);
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        netReading = false;
                        int show = net == null ? -2 : bars; // -2 no network, -1 wired, 0-5 Wi-Fi signal
                        if (show != wifiShown)
                        {
                            if (show == -2) searchingSince = DateTime.UtcNow; // (lost it: the searching sweep plays up to 2 min)
                            wifiShown = show; wifi.Child = BarIcons.Wifi(show); // (only when it changed)
                            Motion.Recheck(); // (a sweep on the old icon stops; one starts on the new)
                        }
                        // Settings > General "Icon Colours": red with Wi-Fi off, amber connected without internet
                        bool off = IconColors.On("wifi") && Radios.Wifi != null && !wifiRadio, limited = IconColors.On("wifi") && net != null && !Net.Online;
                        BarIcons.Ink(wifi.Child, off ? IconColors.Brush(IconColors.Red) : limited ? IconColors.Brush(IconColors.Orange) : Theme.BarInk);
                        wifi.Opacity = net == null && !off ? 0.55 : 1;
                    }));
                });
            }
            Volume.Watch(); // (re-registers only if the output changed, e.g. headphones connected)
            double vol = Volume.Muted ? 0 : Volume.Level; // (muted: the x, as the volume pop-up shows)
            if (vol != soundShown) ShowSound(vol);
            wifiRadio = Radios.On(Radios.Wifi);
            chargingNow = (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0 && pct < 100; // (plugged in but held at the charge limit: no pulse)
            string mode = StatusMenus.PowerMode();
            Color? level = StatusMenus.BatteryColor(pct, charging, mode);
            if (IconColors.On("battery") && !charging) { if (pct < 10) level = IconColors.Red; else if (pct < 20) level = IconColors.Yellow; else if (level == IconColors.Red) level = null; } // (yellow under 20%, red under 10%)
            FillColor(level);
            Motion.Recheck();
            if (btConnected && IconColors.On("bluetooth")) // (light/dark flipped meanwhile: the blue for this bar)
            {
                var btPath = ((Grid)bluetooth.Child).Children.OfType<Path>().FirstOrDefault();
                var stroke = btPath == null ? null : btPath.Stroke as SolidColorBrush;
                if (stroke != null && !stroke.HasAnimatedProperties && stroke.Color != BtBlue) btPath.Stroke = new SolidColorBrush(BtBlue);
            }
            bool btOn = Radios.On(Radios.Bt);
            bluetooth.Opacity = btOn ? 1 : 0.45;
            if (btKnown && btOn && !btWasOn && IsVisible && Motion.Rich("bt_on")) // turned on: pops in (or rises in from below)
            {
                if (Motion.Style("bt_on") == 0) Motion.Pop(bluetooth.Child, "bt_on", 0.3, 420);
                else Motion.RiseIn((FrameworkElement)bluetooth.Child, "bt_on", 6, 420);
            }
            btWasOn = btOn; btKnown = true;
            nowBar.Update();
            if (charging) Toggles.ResumeAutoSaver(); // plugged in: Energy Saver's own low-battery level back if it was switched off at low battery
        }

        void OnForeground(IntPtr h)
        {
            if (PresentationSource.FromVisual(this) == null || Off) return; // closed (Glass is quitting) or switched off
            observedForeground = h;
            bool full = Glass.Focus.Fullscreen();
            fullNow = full;
            // Settings > Menu Bar "Full-screen video and games": a clock pill (the top edge brings the bar) / hidden. Never
            // over a game: hidden whenever one is running
            fullPill = full && Settings.Get("bar_fullscreen", "pill") == "pill" && VideoFront(h);
            Visibility = full && !fullPill ? Visibility.Hidden : Visibility.Visible;
            Restyle(h, true);
            if (full)
            {
                if (fullPill) Native.SetWindowPos(Handle, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
                return;
            }
            bool fromTray = FromTrayClick(h);
            if (fromTray) BelowBar(h);
            // (not for a tray app's hidden window or a menu: the bar jumped above the right-click menu the app opened just after)
            if (Native.IsWindowVisible(h) && Native.ClassOf(h) != "#32768" && !fromTray)
                Native.SetWindowPos(Handle, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
            int pid;
            Native.GetWindowThreadProcessId(h, out pid);
            int iconPixels = (int)Math.Ceiling(16 * Dpi);
            if (pid == 0 || pid == Native.Pid ||
                (h == foregroundApp && iconPixels == foregroundIconPixels)) return;
            string cls = Native.ClassOf(h), exe = Native.ProcessPath(pid);
            // A hidden helper window or tool popup taking the front (ASUS Monitor Control on the desktop) isn't an app:
            // with no app window open it's the desktop, otherwise the name stays as it was. It's never remembered as
            // the app in front (the app menu would act on it).
            RECT wr;
            bool desk = cls == "Progman" || cls == "WorkerW";
            bool real = desk || (Native.IsWindowVisible(h) && !Native.IsIconic(h) && (Native.GetWindowLong(h, Native.GWL_EXSTYLE) & 0x80) == 0 &&
                Native.GetWindowRect(h, out wr) && wr.Right - wr.Left > 100 && wr.Bottom - wr.Top > 60); // (0x80: WS_EX_TOOLWINDOW)
            if (!real)
            {
                if (!Glass.Windows.List().Any(w => !Native.IsIconic(w.Handle))) { foregroundApp = IntPtr.Zero; SetApp("Desktop", null); ShowAppMenus(IntPtr.Zero, null); }
                return;
            }
            foregroundApp = h;
            foregroundIconPixels = iconPixels;
            if (desk) { SetApp("Desktop", null); ShowAppMenus(IntPtr.Zero, null); return; }
            ShowAppMenus(h, exe);
            if (cls == "CabinetWClass") { SetApp("File Explorer", exe != null ? Glass.Icons.Get(exe, iconPixels) : null); return; }
            AppEntry a = Catalog.Find(exe, Native.WindowAumid(h) ?? Native.ProcessAumid(pid));
            string name = a != null ? a.Name : null;
            if (name == null && exe != null)
                try { name = System.Diagnostics.FileVersionInfo.GetVersionInfo(exe).FileDescription; } catch { }
            if (string.IsNullOrWhiteSpace(name)) name = exe != null ? System.IO.Path.GetFileNameWithoutExtension(exe) : Native.Title(h);
            SetApp(name, (a != null ? Glass.Icons.Get(a.Parsing, iconPixels) : null) ?? (exe != null ? Glass.Icons.Get(exe, iconPixels) : null));
        }

        // Full brightness while the mouse is near the top (or a menu is open); 55% after 2 minutes away
        void Dim()
        {
            // A game can go fullscreen without the front window changing: re-check every second too
            Events.FollowFront();
            bool full = Glass.Focus.Fullscreen();
            if (full != fullNow) OnForeground(Native.GetForegroundWindow());
            if (displayWaiting && !full) { displayWaiting = false; RefreshDisplay(); }
            POINT p;
            Native.GetCursorPos(out p);
            DateTime now = DateTime.UtcNow;
            if (p.Y < (BarHeight + 60) * Dpi || Dropdown.IsOpen) nearAt = now;
            bool dim = (now - nearAt).TotalSeconds > 120;
            if (dim == dimmed) return;
            dimmed = dim;
            face.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(dim ? 0.55 : 1, TimeSpan.FromMilliseconds(dim ? 1500 : 200)));
            // The clock and tray icons never change place, so they dim further (~45% overall, like a TV's logo dimming)
            foreach (UIElement e in new UIElement[] { clock, date, tray })
                e.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(dim ? 0.8 : 1, TimeSpan.FromMilliseconds(dim ? 1500 : 200)));
        }

        // ---------------------------------------------------------- the dynamic menu bar (round 6, owner approved)
        // One window, one layout (the islands) in every style. "Full bar" is a plate of the bar's colour behind the islands
        // that fades in (they melt into it) and out; "Minimal" lifts the islands away and leaves a clock pill until the
        // mouse touches the top edge (the same pill over full-screen video). Transforms and opacity only: the window never
        // changes size, and its region follows each frame (Shape, Reshape). The top strip stays kept for windows in every
        // style but Minimal, so nothing slides under the islands.

        public static string Style
        {
            get
            {
                if (testStyle != null) return testStyle;
                string old = Settings.Get("islands", null); // (the old switch: off was the full bar)
                string st = Settings.Get("bar_style", old == "0" ? "full" : "islands");
                return st == "auto" || st == "full" || st == "minimal" ? st : "islands";
            }
        }
        static string testStyle;

        Border plate, pill, focusItem;
        Grid stage;
        readonly TranslateTransform lift = new TranslateTransform();
        readonly TextBlock pillClock = Label("");
        readonly StackPanel menuTitles = new StackPanel { Orientation = Orientation.Horizontal };
        bool plateWant, plateShown, collapsedNow, revealed, fullNow, fullPill, pillQuiet;
        DateTime edgeNear;
        DispatcherTimer edge;
        int notesSeen;
        IntPtr styledFor;

        // Plate or islands: Full bar always; Automatic (and Islands set to melt) with a maximised app in front; never under the pill
        internal static bool PlateFor(string style, bool melt, bool maximised, bool pillShown)
        {
            return !pillShown && (style == "full" || (style == "auto" || style == "islands" && melt) && maximised);
        }

        // The full-screen clock pill only over a browser or a video player; any other full-screen app (a game) gets none
        static readonly string[] VideoApps = { "vlc", "mpc-hc", "mpc-hc64", "mpc-be", "mpc-be64", "potplayer", "potplayermini", "potplayermini64", "mpv", "kodi", "plex", "wmplayer", "stremio", "video.ui" };
        static readonly string[] VideoStoreApps = { "netflix", "zunevideo", "media.player", "disney", "primevideo", "amazonvideo", "youtube", "hulu", "plex" };
        static bool VideoFront(IntPtr h)
        {
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string name = System.IO.Path.GetFileNameWithoutExtension(Native.ProcessPath(pid) ?? "").ToLowerInvariant();
            if (name == "applicationframehost") { string id = (Native.WindowAumid(h) ?? "").ToLowerInvariant(); return VideoStoreApps.Any(id.Contains); }
            return IsVideoApp(name);
        }
        internal static bool IsVideoApp(string name) { return IconLayer.Browsers.Contains(name) || VideoApps.Contains(name); }

        // The top strip is kept for windows in every style but Minimal (and auto-hide)
        internal static bool ReserveWanted(string style) { return style != "minimal" && !Settings.On("bar_autohide", false); }

        void Restyle(IntPtr h, bool animate)
        {
            if (plate == null) return;
            if (h != IntPtr.Zero) // (Glass's own panels and menus, a context menu: the look stays as it was for the app under them)
            {
                int pid; Native.GetWindowThreadProcessId(h, out pid);
                if (pid == Native.Pid || Native.ClassOf(h) == "#32768" || !Native.IsWindowVisible(h)) h = styledFor; else styledFor = h;
            }
            string style = Style;
            Plate(PlateFor(style, Settings.Get("bar_maximised", "stay") == "melt", Maximised(h), fullPill), animate);
            bool watch = style == "minimal" || fullPill;
            if (watch)
            {
                if (edge == null) { edge = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) }; edge.Tick += (s, e) => EdgeWatch(); }
                if (!edge.IsEnabled) { revealed = false; edge.Start(); }
            }
            else if (edge != null) { edge.Stop(); revealed = false; }
            // Minimal over a maximised app: no pill (it would sit on the app's Close button); the top edge still brings the bar
            pillQuiet = style == "minimal" && !fullPill && Maximised(h);
            var pillVis = pillQuiet ? Visibility.Collapsed : Visibility.Visible;
            if (collapsedNow && pill.Visibility != pillVis) { pill.Visibility = pillVis; shaped = null; Shape(); }
            Collapse(watch && !revealed, animate);
            bool strip = ReserveWanted(style);
            if (!strip && reserved > 0) Unreserve();
            else if (strip && reserved == 0 && !Off && !App.ShotMode && IsLoaded) Reserve();
        }

        bool Maximised(IntPtr h)
        {
            if (h == IntPtr.Zero || !Native.IsWindowVisible(h) || !Native.IsZoomed(h) || Native.IsIconic(h)) return false;
            RECT r;
            return Native.GetWindowRect(h, out r) && r.Left < SystemParameters.PrimaryScreenWidth * Dpi && r.Right > 0 && r.Top < (BarHeight + 20) * Dpi; // (on the bar's screen)
        }

        void Plate(bool on, bool animate)
        {
            if (on == plateWant) return;
            plateWant = on;
            if (on) { plateShown = true; shaped = null; Shape(); }
            var a = new DoubleAnimation(on ? 1 : 0, TimeSpan.FromMilliseconds(animate && IsVisible && !Theme.ReduceMotion ? (on ? 260 : 220) : 0)) { EasingFunction = Motion.Standard };
            a.Completed += (s, e) => { if (plateWant == on && !on) { plateShown = false; shaped = null; Shape(); } };
            plate.BeginAnimation(OpacityProperty, a);
        }

        void Collapse(bool on, bool animate)
        {
            if (on == collapsedNow) return;
            collapsedNow = on;
            var d = TimeSpan.FromMilliseconds(animate && IsVisible && !Theme.ReduceMotion ? (on ? 220 : 170) : 0);
            if (on) { if (!pillQuiet) pill.Visibility = Visibility.Visible; }
            else stage.Visibility = Visibility.Visible; // (back before it slides down)
            lift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(on ? -(BarHeight + 2) : 0, d) { EasingFunction = Motion.Standard });
            stage.BeginAnimation(OpacityProperty, new DoubleAnimation(on ? 0 : 1, d));
            var fade = new DoubleAnimation(on ? 1 : 0, d);
            fade.Completed += (s, e) =>
            {
                if (!collapsedNow) pill.Visibility = Visibility.Collapsed;
                else stage.Visibility = Visibility.Hidden; // (lifted away: its live loops (Now Bar, charging, Wi-Fi...) stop)
                shaped = null; Shape();
                Motion.Recheck();
            };
            pill.BeginAnimation(OpacityProperty, fade);
            Reshape((int)d.TotalMilliseconds + 40);
            Motion.Recheck(); // (the bar's live loops stop while it's away)
        }

        // Minimal and the full-screen pill: the mouse at the top edge brings the bar; 0.6 s away from it (no menu open), it goes
        void EdgeWatch()
        {
            if (Off || !IsVisible) return;
            POINT p; Native.GetCursorPos(out p);
            DateTime now = DateTime.UtcNow;
            bool busy = Dropdown.IsOpen || GlassMenu.IsOpen || nowBar.CardOpen;
            if (p.Y <= 1 && p.X >= 0 && p.X < SystemParameters.PrimaryScreenWidth * Dpi) { revealed = true; edgeNear = now; }
            else if (busy || revealed && p.Y <= (BarHeight + 6) * Dpi) edgeNear = now;
            else if (revealed && (now - edgeNear).TotalSeconds > 0.6) revealed = false;
            Collapse(!revealed, true);
        }

        // The right island on screen, in DIPs: Control Center grows out of it and shrinks back into it (GlassWindow.MorphFrom/To)
        public Rect RightIslandRect()
        {
            if (rightIsland == null || !rightIsland.IsVisible || collapsedNow) return Rect.Empty;
            Point p = rightIsland.PointToScreen(new Point(0, 0));
            double dpi = Dpi;
            return new Rect(p.X / dpi, p.Y / dpi, rightIsland.ActualWidth, rightIsland.ActualHeight);
        }

        // Settings > Menu Bar "Size": the window, the islands, the pill and the tray buttons; the strip for windows follows
        void ApplySize()
        {
            bool want = testCompact ?? Settings.Get("bar_size", "regular") == "compact";
            if (want == compact && Height == BarHeight) return;
            compact = want;
            Height = BarHeight;
            bar.Height = plate.Height = ((FrameworkElement)Content).Height = BarHeight;
            foreach (Border b in new[] { leftIsland, rightIsland, trayIsland, pill })
                if (b != null) { b.Height = BarHeight - 4; b.CornerRadius = new CornerRadius((BarHeight - 4) / 2); }
            if (middleIsland != null) middleIsland.Margin = new Thickness(0, (BarHeight - 24) / 2, 8, 0);
            pinnedTray.Clear(); hiddenTray.Clear();
            BuildTray(); // (each button's height)
            if (reserved > 0) SetPos();
            else if (IsLoaded) PlaceBar(Native.MonitorArea(Native.PrimaryMonitor()));
            shaped = null;
        }

        // A new notification: the clock (or the Minimal pill) swells once
        void NotePulse()
        {
            int n = Notify.Current.Count;
            if (n > notesSeen && IsVisible && Motion.Rich("clock"))
            {
                Motion.Swell(collapsedNow ? (UIElement)pill : clockBox, "clock", 520, 1, 1.12, 1);
                Reshape(560);
            }
            notesSeen = n;
        }

        // Settings > Menu Bar: a small drawing of the bar as the choices stand (redraw after each change)
        public static FrameworkElement Preview(out Action redraw)
        {
            var screen = new Border
            {
                Width = 400, Height = 84, CornerRadius = new CornerRadius(10), ClipToBounds = true, Margin = new Thickness(0, 6, 0, 6), HorizontalAlignment = HorizontalAlignment.Center,
                Background = new LinearGradientBrush(Color.FromRgb(52, 86, 156), Color.FromRgb(146, 88, 168), 20),
            };
            var host = new Grid();
            screen.Child = host;
            redraw = () =>
            {
                host.Children.Clear();
                string style = Style;
                double h = Settings.Get("bar_size", "regular") == "compact" ? 15 : 17, ph = h - 3;
                var fill = new SolidColorBrush(BarColour());
                Brush ink = Theme.BarInk;
                Func<string, TextBlock> words = t => new TextBlock { Text = t, FontFamily = Theme.Text, FontSize = 8.5, Foreground = ink, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(3, 0, 3, 0) };
                Func<string, TextBlock> glyph = g => new TextBlock { Text = g, FontFamily = Icons, FontSize = 8, Foreground = ink, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 2, 0) };
                Func<UIElement[], HorizontalAlignment, Border> island = (parts, side) =>
                {
                    var row = new StackPanel { Orientation = Orientation.Horizontal };
                    foreach (var part in parts) row.Children.Add(part);
                    return new Border { Background = fill, CornerRadius = new CornerRadius(ph / 2), Height = ph, Padding = new Thickness(4, 0, 4, 0), Child = row, HorizontalAlignment = side, VerticalAlignment = VerticalAlignment.Center };
                };
                DateTime now = DateTime.Now;
                string clk = ClockText(now, false, CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.StartsWith("H"));
                string cs = ClockStyle;
                string when = cs == "full" ? now.ToString("ddd d MMM", CultureInfo.CurrentCulture) + " " + clk : cs == "day" ? now.ToString("ddd", CultureInfo.CurrentCulture) + " " + clk : clk;
                var strip = new Grid { Height = h, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 2, 0, 0) };
                if (style == "full") strip.Children.Add(new Border { Background = fill, Margin = new Thickness(0, -2, 0, 0) });
                if (style == "minimal")
                    strip.Children.Add(island(new UIElement[] { words(clk) }, HorizontalAlignment.Right));
                else
                {
                    var battery = new Border { Width = 11, Height = 6, BorderBrush = ink, BorderThickness = new Thickness(0.8), CornerRadius = new CornerRadius(1.5), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 2, 0), Child = new Border { Background = ink, Margin = new Thickness(0.8), Width = 6, HorizontalAlignment = HorizontalAlignment.Left } };
                    var rightParts = new List<UIElement>();
                    string bt = Settings.Get("bar_battery_text", Settings.On("battery_pct", true) ? "both" : "icon");
                    if (Settings.On("bar_sound", true)) rightParts.Add(glyph(""));
                    if (bt == "both") rightParts.Add(words("62%"));
                    rightParts.Add(battery);
                    if (Settings.On("bar_bt", true)) rightParts.Add(glyph(""));
                    if (Settings.On("bar_wifi", true)) rightParts.Add(glyph(""));
                    if (Settings.On("bar_focus", true)) rightParts.Add(glyph(""));
                    rightParts.Add(words(when));
                    var right = island(rightParts.ToArray(), HorizontalAlignment.Right);
                    right.Margin = new Thickness(0, 0, 4, 0);
                    var leftParts = new List<UIElement> { new Border { Width = 8, Height = 6, CornerRadius = new CornerRadius(2), Background = ink, Margin = new Thickness(3, 0, 3, 0), VerticalAlignment = VerticalAlignment.Center } };
                    var name = words("Notes"); name.FontWeight = FontWeights.SemiBold; leftParts.Add(name);
                    if (Settings.Get("bar_left", "name") == "menus") leftParts.Add(words("File  Edit  View  Window  Help"));
                    var left = island(leftParts.ToArray(), HorizontalAlignment.Left);
                    left.Margin = new Thickness(4, 0, 0, 0);
                    strip.Children.Add(left);
                    string idle = Settings.Get("bar_idle", "hide");
                    if (idle != "hide")
                    {
                        var mid = island(new UIElement[] { words(idle == "date" ? now.ToString("ddd d MMM", CultureInfo.CurrentCulture) : "☀ 21° Sunny") }, HorizontalAlignment.Right);
                        right.Loaded += (s, e) => mid.Margin = new Thickness(0, 0, right.ActualWidth + 8, 0);
                        strip.Children.Add(mid);
                    }
                    strip.Children.Add(right);
                }
                host.Children.Add(strip);
                string note = style == "auto" ? "Full bar when an app is maximised" : style == "minimal" ? "Touch the top edge for the whole bar" : style == "islands" && Settings.Get("bar_maximised", "stay") == "melt" ? "Melts into a bar when an app is maximised" : null;
                if (note != null) host.Children.Add(new TextBlock { Text = note, FontFamily = Theme.Text, FontSize = 10, Foreground = Brushes.White, Opacity = 0.85, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 8) });
            };
            redraw();
            return screen;
        }

        // Self-check (--shot): each style's plate, pill and strip for windows; the full bar's region is the whole strip;
        // Compact is 26 px; the plate rule for maximised windows. Settings are not touched (test overrides), restored after
        public string StyleCheck()
        {
            var fails = new List<string>();
            try
            {
                foreach (string st in new[] { "islands", "auto", "full", "minimal" })
                {
                    testStyle = st;
                    int before = reserved;
                    Restyle(IntPtr.Zero, false);
                    // The real strip for windows: kept or given back as the style says (in shot mode Glass never reserves: unchanged)
                    if (App.ShotMode ? reserved != before : !Off && (reserved > 0) != ReserveWanted(st)) fails.Add(st + ": the strip for windows is " + (reserved > 0 ? "kept" : "given back"));
                    if (plateWant != (st == "full")) fails.Add(st + ": bar plate " + (plateWant ? "on" : "off"));
                    if (collapsedNow != (st == "minimal")) fails.Add(st + ": " + (collapsedNow ? "collapsed" : "not collapsed"));
                    if (ReserveWanted(st) == (st == "minimal") && !Settings.On("bar_autohide", false)) fails.Add(st + ": strip for windows " + (ReserveWanted(st) ? "kept" : "given back"));
                    if (st == "full")
                    {
                        shaped = null; Shape();
                        string whole = "," + (int)Math.Round(plate.ActualWidth * Dpi) + "," + (int)Math.Round(BarHeight * Dpi);
                        if (shaped == null || !shaped.Contains(whole)) fails.Add("full: the window region is not the whole strip");
                    }
                }
                if (!PlateFor("auto", false, true, false) || PlateFor("auto", false, false, false) || PlateFor("islands", false, true, false) || !PlateFor("islands", true, true, false) || PlateFor("full", false, false, true))
                    fails.Add("the plate rule for maximised windows and the full-screen pill");
                if (!IsVideoApp("chrome") || !IsVideoApp("vlc") || IsVideoApp("eldenring") || IsVideoApp("cs2") || IsVideoApp(""))
                    fails.Add("the full-screen clock pill: only over browsers and video players, never a game");
                testCompact = true;
                ApplySize();
                if (Height != 26 || leftIsland.Height != 22 || pill.Height != 22) fails.Add("Compact is not 26 px");
            }
            catch (Exception e) { fails.Add(e.GetType().Name); }
            finally
            {
                testStyle = null; testCompact = null;
                ApplySize();
                Restyle(observedForeground, false);
            }
            return fails.Count == 0 ? "PASS menu bar styles: islands, automatic, full bar, minimal (plate, pill, strip for windows), compact size"
                                    : "FAIL menu bar styles: " + string.Join("; ", fails);
        }

        // ---- Now Bar (NowBar.cs) and its file shelf: files dropped anywhere on the bar wait in it

        public readonly NowBar nowBar = new NowBar();

        // Windows tells an admin window nothing while a file is dragged over it, only the drop; so the bar watches
        // the mouse: button held over the bar, not on Glass itself, no window being moved = a drag (the Now Bar says "drop here")
        void WatchDrag()
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            t.Tick += (s, e) =>
            {
                bool idle = !IsVisible || !Spectrum.ScreenIsOn; // (hidden under a game, or the screen off: once a second)
                var want = TimeSpan.FromMilliseconds(idle ? 1000 : 100);
                if (t.Interval != want) t.Interval = want;
                POINT p; Native.GetCursorPos(out p);
                bool over = !idle && Native.WindowFromPoint(p) == Handle && !IsMouseOver && (Native.GetAsyncKeyState(1) & 0x8000) != 0 && !Native.MovingWindow();
                nowBar.DragOver(over);
            };
            t.Start();
        }

        // The app in front: its small icon, then its name in bold
        void SetApp(string name, ImageSource icon)
        {
            bool changed = app.Text != name && app.Text.Length > 0;
            app.Text = name;
            if (changed && IsVisible && !Theme.ReduceMotion) // (the new app's name slides in)
            {
                var move = front.RenderTransform as TranslateTransform;
                if (move == null) front.RenderTransform = move = new TranslateTransform();
                move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(10, 0, TimeSpan.FromMilliseconds(240)) { EasingFunction = Motion.Standard });
                front.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(200)));
            }
            appIcon.Source = icon;
            appIcon.Visibility = icon != null ? Visibility.Visible : Visibility.Collapsed;
        }

        // Round 5 (owner approved): only the icons you keep stay in the bar; the rest wait behind "›› N", a glass grid that
        // drops down under it. Dragging an icon from the grid onto the bar keeps it there; dragging one off the bar into
        // the grid (the grid opens as the drag starts) tucks it away. Both are remembered by program file name (Slack's
        // folder changes with every update). Kept: Windows' "show in corner" icons and Glass's pins, unless you tucked
        // them away. The buttons are the same in both places: hover, badges, tooltips and every click work as before.
        readonly List<TrayIcon> pinnedTray = new List<TrayIcon>(), hiddenTray = new List<TrayIcon>();

        public void BuildTray() { UpdateTray(Enumerable.Reverse(TrayService.Shown).ToList(), Promoted()); }

        // Tray icons you keep out in the bar, besides the ones Windows shows in its corner; and the ones you tucked away
        public static HashSet<string> TrayPins = Names("tray_pins"), TrayTucked = Names("tray_hidden");
        static HashSet<string> Names(string key) { return new HashSet<string>(Settings.Get(key, "").Split('|').Where(p => p.Length > 0), StringComparer.OrdinalIgnoreCase); }
        public static void PinTray(string exe, bool on)
        {
            if (string.IsNullOrEmpty(exe)) return;
            string file = System.IO.Path.GetFileName(exe);
            if (on) { TrayPins.Add(file); TrayTucked.Remove(file); } else { TrayPins.Remove(file); TrayTucked.Add(file); }
            Settings.Set("tray_pins", string.Join("|", TrayPins));
            Settings.Set("tray_hidden", string.Join("|", TrayTucked));
            if (Current != null) Current.BuildTray();
        }
        // In the bar (the Settings switch shows this): pinned, or shown by Windows and not tucked away
        public static bool TrayKept(string exe, HashSet<string> promotedExes)
        {
            string file = System.IO.Path.GetFileName(exe ?? "");
            return !TrayTucked.Contains(file) && (TrayPins.Contains(file) || promotedExes != null && promotedExes.Contains(exe ?? ""));
        }
        public static bool TrayKept(string exe) { return TrayKept(exe, Promoted()); }

        void UpdateTray(List<TrayIcon> all, HashSet<string> promoted)
        {
            // A stable order (by app, not by when each icon last re-registered: they jumped around)
            all = all.OrderBy(t => System.IO.Path.GetFileNameWithoutExtension(t.Exe ?? ""), StringComparer.OrdinalIgnoreCase).ThenBy(t => t.Id).ToList();
            var pinned = all.Where(t => TrayKept(t.Exe, promoted)).ToList();
            var hidden = all.Except(pinned).ToList();
            if (pinnedTray.SequenceEqual(pinned) && hiddenTray.SequenceEqual(hidden))
            {
                for (int i = 0; i < hidden.Count && i < moreButtons.Count; i++) RefreshTrayButton(moreButtons[i], hidden[i]);
                int offset = hidden.Count == 0 ? 0 : 1;
                for (int i = 0; i < pinned.Count; i++) RefreshTrayButton((Border)tray.Children[i + offset], pinned[i]);
                return;
            }
            tray.Children.Clear();
            pinnedTray.Clear(); pinnedTray.AddRange(pinned);
            hiddenTray.Clear(); hiddenTray.AddRange(hidden);
            OpenMore = null;
            if (hidden.Count > 0)
            {
                var label = new TextBlock { Text = "›› " + hidden.Count, FontFamily = Theme.Text, FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Theme.BarInk, VerticalAlignment = VerticalAlignment.Center };
                moreButton = Item(label, () => ShowMore(false), hidden.Count + " more");
                tray.Children.Add(moreButton);
                OpenMore = () => ShowMore(true);
            }
            else { moreButton = null; if (MoreOpen) Dropdown.CloseAll(); }
            foreach (TrayIcon t in pinned) tray.Children.Add(TrayButton(t));
            if (MoreOpen) moreDrop.Rebuild();
        }

        bool trayTesting;
        Border moreButton;
        Dropdown moreDrop;
        readonly List<Border> moreButtons = new List<Border>();
        bool MoreOpen { get { return moreDrop != null && Dropdown.Current == moreDrop && moreDrop.Showing; } }
        const string TrayDrag = "GlassTrayExe";

        // The grid of the other icons, under "›› N" (open: only opens, for a drag from the bar and --shot)
        void ShowMore(bool open)
        {
            if (moreButton == null || open && MoreOpen) return;
            int columns = Math.Max(1, Math.Min(6, hiddenTray.Count));
            Dropdown.Toggle("tray_more", moreButton, Math.Max(150, columns * 38 + 28), d =>
            {
                moreDrop = d;
                moreButtons.Clear();
                var grid = new WrapPanel { Width = columns * 38, Margin = new Thickness(4, 2, 4, 2), AllowDrop = true, Background = Brushes.Transparent };
                foreach (TrayIcon t in hiddenTray)
                {
                    var b = TrayButton(t);
                    b.Width = 36; b.Height = 32; b.Margin = new Thickness(1);
                    moreButtons.Add(b);
                    grid.Children.Add(b);
                }
                grid.Drop += (s, e) => { string exe = e.Data.GetData(TrayDrag) as string; if (exe != null) PinTray(exe, false); e.Handled = true; };
                d.Add(grid);
                d.Add(Dropdown.Info("Drag an icon onto the menu bar to keep it there, or off the bar into here to tuck it away."));
            });
        }

        // Dragging a tray button (more than a few pixels with the left button down): from the bar, the grid opens to take it
        void TrayDraggable(Border b, TrayIcon icon, Action dragged)
        {
            Point? down = null;
            b.PreviewMouseLeftButtonDown += (s, e) => down = e.GetPosition(b);
            b.PreviewMouseLeftButtonUp += (s, e) => down = null;
            b.PreviewMouseMove += (s, e) =>
            {
                if (down == null || e.LeftButton != System.Windows.Input.MouseButtonState.Pressed || string.IsNullOrEmpty(icon.Exe)) return;
                Vector moved = e.GetPosition(b) - down.Value;
                if (Math.Abs(moved.X) < 6 && Math.Abs(moved.Y) < 6) return;
                down = null;
                dragged();
                bool inBar = tray.Children.Contains(b);
                if (inBar) ShowMore(true);
                b.Opacity = 0.4;
                try
                {
                    DragDrop.DoDragDrop(b, new DataObject(TrayDrag, icon.Exe), DragDropEffects.Move);
                    // The bar has no OLE drop target (RevokeDragDrop, for the Now Bar's shelf): an icon from the grid let go
                    // over the bar is read from where the mouse is
                    POINT p; RECT r;
                    if (!inBar && Native.GetCursorPos(out p) && Native.GetWindowRect(Handle, out r) && p.X >= r.Left && p.X < r.Right && p.Y >= r.Top && p.Y < r.Bottom) PinTray(icon.Exe, true);
                }
                catch (Exception ex) { Log.Write("tray drag: " + ex.GetType().Name); }
                finally { b.Opacity = 1; }
            };
        }

        static double MeasureTray(StackPanel panel)
        {
            panel.BeginAnimation(WidthProperty, null);
            panel.Width = double.NaN;
            panel.Measure(new Size(double.PositiveInfinity, BarHeight));
            return panel.DesiredSize.Width;
        }

        public static string TrayLayoutCheck()
        {
            var panel = new StackPanel { Orientation = Orientation.Horizontal, Width = 0 };
            panel.Children.Add(new Border { Width = 22, Height = 16 });
            panel.Children.Add(new Border { Width = 20, Height = 16 });
            return (MeasureTray(panel) == 42 ? "PASS" : "FAIL") + " tray layout: collapsed icons measure at their full width";
        }

        // Self-check (the name --shot calls): what stays in the bar and what goes behind "›› N"; tucking away beats
        // Windows' corner; an icon update keeps its button; the choice is remembered (settings restored after)
        public void CheckTrayAnimation(Action<string> done)
        {
            trayTesting = true;
            string pins = Settings.Get("tray_pins", ""), tucked = Settings.Get("tray_hidden", "");
            var keepPins = new HashSet<string>(TrayPins, StringComparer.OrdinalIgnoreCase); var keepTucked = new HashSet<string>(TrayTucked, StringComparer.OrdinalIgnoreCase);
            string failure = null;
            try
            {
                TrayPins.Clear(); TrayTucked.Clear();
                var icons = new[] { @"C:\Apps\Alpha.exe", @"C:\Apps\Beta.exe", @"C:\Apps\Gamma.exe", @"C:\Apps\Delta.exe" }.Select((e, i) => new TrayIcon { Exe = e, Id = (uint)i, Tip = "Tray test " + i }).ToList();
                var corner = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { @"C:\Apps\Beta.exe" };
                TrayPins.Add("Delta.exe");
                UpdateTray(icons, corner);
                if (!pinnedTray.Select(t => t.Exe).SequenceEqual(new[] { @"C:\Apps\Beta.exe", @"C:\Apps\Delta.exe" })) failure = "kept icons were not Windows' corner one and the pinned one";
                else if (hiddenTray.Count != 2 || moreButton == null || !tray.Children.Contains(moreButton)) failure = "no \"›› 2\" for the other two";
                var button = (Border)tray.Children[1];
                icons[1].Tip = "Updated";
                UpdateTray(icons, corner);
                if (failure == null && (!ReferenceEquals(tray.Children[1], button) || !Equals(button.ToolTip, "Updated"))) failure = "an icon update replaced or failed to refresh its button";
                TrayTucked.Add("Beta.exe");
                UpdateTray(icons, corner);
                if (failure == null && pinnedTray.Any(t => t.Exe.EndsWith("Beta.exe"))) failure = "a tucked-away icon stayed in the bar";
                TrayTucked.Clear(); TrayPins.Clear();
                UpdateTray(icons, new HashSet<string>());
                if (failure == null && (pinnedTray.Count != 0 || hiddenTray.Count != 4)) failure = "with nothing kept, icons stayed in the bar";
            }
            catch (Exception e) { failure = e.GetType().Name; }
            finally
            {
                TrayPins.Clear(); TrayPins.UnionWith(keepPins); TrayTucked.Clear(); TrayTucked.UnionWith(keepTucked);
                if (Settings.Get("tray_pins", "") != pins || Settings.Get("tray_hidden", "") != tucked) failure = failure ?? "the check changed your saved choices";
                trayTesting = false;
                pinnedTray.Clear(); hiddenTray.Clear();
                BuildTray();
            }
            done(failure == null ? "PASS tray: kept icons in the bar, the rest behind ›› N, tucking away wins, buttons reused" : "FAIL tray: " + failure);
        }

        // Exe paths Windows shows on the taskbar ("Other system tray icons" switched on)
        static System.Collections.Generic.HashSet<string> promoted;
        static DateTime promotedAt;
        static System.Collections.Generic.HashSet<string> Promoted()
        {
            if (promoted != null && (DateTime.UtcNow - promotedAt).TotalSeconds < 30) return promoted;
            promotedAt = DateTime.UtcNow;
            var set = promoted = new System.Collections.Generic.HashSet<string>(StringComparer.OrdinalIgnoreCase);
            try
            {
                using (var root = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Control Panel\NotifyIconSettings"))
                    if (root != null)
                        foreach (string name in root.GetSubKeyNames())
                            using (var k = root.OpenSubKey(name))
                            {
                                string path = k.GetValue("ExecutablePath") as string;
                                if (path == null || !(k.GetValue("IsPromoted") is int) || (int)k.GetValue("IsPromoted") != 1) continue;
                                // Paths can start with a known-folder id, e.g. {6D809377-...}\Steam\steam.exe
                                int end = path.StartsWith("{") ? path.IndexOf('}') : -1;
                                if (end > 0) { string root2 = Native.KnownFolder(new Guid(path.Substring(1, end - 1))); if (root2 != null) path = root2 + path.Substring(end + 1); }
                                set.Add(path);
                            }
            }
            catch (Exception e) { Log.Write(e); }
            return set;
        }

        // One tray icon: left/right click go to the app as if its taskbar icon was clicked. The tray stays open: tucking it
        // away on the first click moved the icon, so a double-click never landed and single-click popups lost their place.
        Border TrayButton(TrayIcon icon)
        {
            var img = new Image { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, SnapsToDevicePixels = true };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
            var slot = new Grid { Width = 16, Height = 16 };
            slot.Children.Add(img);
            var b = new Border { Padding = new Thickness(7, 0, 7, 0), Height = BarHeight - 6, Margin = islands ? new Thickness(0, 1, 0, 1) : new Thickness(0, 3, 0, 3), CornerRadius = new CornerRadius(6), Background = Brushes.Transparent, Child = slot };
            RefreshTrayButton(b, icon);
            Theme.Hover(b, Brushes.Transparent);
            bool doubled = false, dragged = false;
            TrayDraggable(b, icon, () => dragged = true);
            // where this icon is on screen, for apps that ask (Shell_NotifyIconGetRect) to place their menu by it
            b.MouseEnter += (s, e) =>
            {
                Point at = b.PointToScreen(new Point(0, 0));
                TrayService.Place(icon, new RECT { Left = (int)at.X, Top = (int)at.Y, Right = (int)(at.X + b.ActualWidth * Dpi), Bottom = (int)(at.Y + b.ActualHeight * Dpi) });
                POINT p; Native.GetCursorPos(out p);
                TrayService.Hover(icon, p, true);
            };
            b.MouseLeave += (s, e) => { POINT p; Native.GetCursorPos(out p); TrayService.Hover(icon, p, false); };
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; if (dragged) { dragged = false; return; } if (doubled) { doubled = false; return; } TrayClicked(icon); POINT p; Native.GetCursorPos(out p); TrayService.Click(icon, false, p); };
            b.MouseLeftButtonDown += (s, e) => { if (e.ClickCount == 2) { doubled = true; TrayClicked(icon); POINT p; Native.GetCursorPos(out p); TrayService.Click(icon, false, p, true); } }; // (no extra click after the double-click)
            // Right-click: the menu opens just under the bar, not over it
            b.MouseRightButtonUp += (s, e) => { TrayClicked(icon); POINT p; Native.GetCursorPos(out p); RECT r; if (Native.GetWindowRect(Handle, out r)) p.Y = r.Bottom; TrayService.Click(icon, true, p); e.Handled = true; };
            return b;
        }

        // A WinUI 3 app (WhatsApp) opening a window knocks other apps' always-on-top windows down (microsoft-ui-xaml #9990):
        // the bar goes back on top, as Seelen UI does. Never over a fullscreen game.
        void ReRaise()
        {
            if (Off || !IsVisible || Glass.Focus.Fullscreen()) return;
            Native.SetWindowPos(Handle, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
            TrayService.KeepOnTop();
        }

        // The app whose tray icon was just clicked: for 3 s its menu or popup goes below the bar and the bar isn't raised over it.
        // Older apps place it at the mouse (inside the bar); Steam's comes from steamwebhelper.exe in Steam's folder.
        int trayPid;
        string trayDir;
        DateTime trayClickedAt;
        void TrayClicked(TrayIcon icon)
        {
            trayPid = icon.Pid;
            trayClickedAt = DateTime.UtcNow;
            string exe = Native.ProcessPath(icon.Pid); // (Explorer's icons: not every Windows window counts)
            trayDir = exe == null || exe.StartsWith(Environment.GetFolderPath(Environment.SpecialFolder.Windows), StringComparison.OrdinalIgnoreCase) ? null : System.IO.Path.GetDirectoryName(exe) + "\\";
        }

        bool FromTrayClick(IntPtr h)
        {
            if (h == IntPtr.Zero || (DateTime.UtcNow - trayClickedAt).TotalSeconds > 3) return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            if (pid == trayPid) return true;
            string exe = trayDir == null ? null : Native.ProcessPath(pid);
            return exe != null && exe.StartsWith(trayDir, StringComparison.OrdinalIgnoreCase);
        }

        // A menu or popup (no title bar, not screen-sized) overlapping the bar moves down to just under it
        void BelowBar(IntPtr h)
        {
            RECT r, bar;
            if (!Native.IsWindowVisible(h) || !Native.GetWindowRect(h, out r) || !Native.GetWindowRect(Handle, out bar)) return;
            bool popup = (Native.GetWindowLong(h, Native.GWL_STYLE) & 0x00C00000) != 0x00C00000 && r.Bottom - r.Top < (bar.Right - bar.Left) / 2;
            if (popup && r.Top < bar.Bottom && r.Bottom > bar.Top)
                Native.SetWindowPos(h, IntPtr.Zero, r.Left, bar.Bottom, 0, 0, Native.SWP_NOSIZE | 0x4 | Native.SWP_NOACTIVATE); // 0x4: SWP_NOZORDER
        }

        void RefreshTrayButton(Border button, TrayIcon icon)
        {
            var image = (Image)((Grid)button.Child).Children[0];
            double dpi = Dpi;
            double width = 16, height = 16; // (scaled to fit: 16 px icons from older apps showed at half size on this 200% screen)
            var shown = TrayService.ForBar(icon, Theme.Light); // (one-colour icons in the bar's own ink)
            if (image.Source != shown) image.Source = shown;
            if (image.Width != width) image.Width = width;
            if (image.Height != height) image.Height = height;
            string tip = string.IsNullOrEmpty(icon.Tip) || TrayService.DrawsOwnTip(icon) ? null : icon.Tip; // (its own hover card instead: two showed)
            if (!Equals(button.ToolTip, tip)) button.ToolTip = tip;
        }

        void QueueDisplayRefresh()
        {
            displayLater.Stop();
            displayLater.Start();
        }

        void RefreshDisplay()
        {
            if (Off || PresentationSource.FromVisual(this) == null) return;
            reservationRetried = false;
            if (reserved > 0) Reserve();
            else PlaceBar(Native.MonitorArea(Native.PrimaryMonitor()));
            OnForeground(Native.GetForegroundWindow());
            if (!trayTesting) BuildTray();
        }

        void PlaceBar(RECT area)
        {
            if (area.Width <= 0) return;
            double dpi = Dpi;
            Width = area.Width / dpi;
            Left = area.Left / dpi;
            Top = area.Top / dpi - (barUp ? 0 : BarHeight + 2); // (auto-hidden: stays out of sight)
        }

        // An app bar along the top: maximized windows start below it (macOS behaviour)
        void Reserve()
        {
            if (Off || (hideWatch != null && hideWatch.IsEnabled) || !ReserveWanted(Style)) return; // switched off / auto-hide / Minimal: the strip stays with the apps (also when Explorer restarts)
            reserved = (int)Math.Round(BarHeight * Dpi);
            Native.ChangeWindowMessageFilterEx(Handle, 0x8000 + 78, 1, IntPtr.Zero); // Explorer's "free area changed" notice reaches admin Glass
            // A copy that was force-closed (an install, a crash) leaves its strip registered for minutes, and the new bar
            // sat below it with a gap above: that strip is taken off first
            long old;
            if (long.TryParse(Settings.Get("bar_hwnd", ""), out old) && old != 0 && old != Handle.ToInt64() && !Native.IsWindow(new IntPtr(old)))
            {
                var stale = new APPBARDATA { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(APPBARDATA)), hWnd = new IntPtr(old) };
                TrayService.Aside(() => Native.SHAppBarMessage(1, ref stale)); // ABM_REMOVE
            }
            Settings.Set("bar_hwnd", Handle.ToInt64().ToString());
            var d = new APPBARDATA { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(APPBARDATA)), hWnd = Handle, uCallbackMessage = 0x8000 + 78 };
            TrayService.Aside(() => Native.SHAppBarMessage(0, ref d)); // ABM_NEW
            SetPos();
            if (hooked) return;
            hooked = true;
            // Explorer restarted: its app bar list starts empty, so the strip is registered again (maximized windows slid under the bar)
            int taskbarCreated = Native.RegisterWindowMessage("TaskbarCreated");
            Native.ChangeWindowMessageFilterEx(Handle, taskbarCreated, 1, IntPtr.Zero);
            HwndSource.FromHwnd(Handle).AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
            {
                if (msg == 0x8000 + 78 && w.ToInt32() == 1) SetPos(); // ABN_POSCHANGED
                else if (msg == taskbarCreated) Dispatcher.BeginInvoke(new Action(Reserve));
                return IntPtr.Zero;
            });
        }

        void SetPos()
        {
            if (reserved == 0) return;
            RECT area = Native.MonitorArea(Native.PrimaryMonitor());
            if (area.Width <= 0) return;
            reserved = (int)Math.Round(BarHeight * Dpi);
            area.Bottom = area.Top + reserved;
            var d = new APPBARDATA { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(APPBARDATA)), hWnd = Handle, uEdge = 1, rc = area }; // top
            TrayService.Aside(() =>
            {
                Native.SHAppBarMessage(2, ref d); // ABM_QUERYPOS
                d.rc.Bottom = d.rc.Top + reserved;
                Native.SHAppBarMessage(3, ref d); // ABM_SETPOS always reports success; the guard checks the work area.
            });
            RECT approved = d.rc.Width > 0 ? d.rc : area;
            requiredWorkTop = approved.Top + reserved;
            PlaceBar(area); // always at the very top (a leftover strip above it would push the approved spot down)
            TrayService.SetHost(approved); // apps asking where the taskbar is open their menus below the bar
            // Explorer sometimes registers the strip without updating the free screen area, or resets it later (seen
            // 12-03 after Glass hides the taskbar: maximized windows stayed under the bar). Any other app bar change
            // makes it recalculate, so every 3 s, if the area doesn't start below the bar, a 1 px invisible app bar
            // comes and goes. Windows then moves maximized windows below the bar by itself.
            if (guard != null) return;
            guard = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
            guard.Tick += (s, e) =>
            {
                if (reserved == 0 || !IsVisible) return;
                if (Native.WorkArea(Native.PrimaryMonitor()).Top >= requiredWorkTop) { reservationRetried = false; return; }
                if (!reservationRetried) { reservationRetried = true; Reserve(); }
                else Nudge();
            };
            guard.Start();
        }

        DispatcherTimer guard;

        static void Nudge()
        {
            var p = new HwndSourceParameters("GlassAppBarNudge") { Width = 1, Height = 1, PositionX = -50, PositionY = -50, WindowStyle = unchecked((int)0x80000000), ExtendedWindowStyle = Native.WS_EX_TOOLWINDOW }; // hidden popup
            using (var src = new HwndSource(p))
            TrayService.Aside(() =>
            {
                var d = new APPBARDATA { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(APPBARDATA)), hWnd = src.Handle, uCallbackMessage = 0x8000 + 79 };
                Native.SHAppBarMessage(0, ref d); // ABM_NEW
                d.uEdge = 1;
                d.rc = new RECT { Left = 0, Top = 0, Right = 1, Bottom = 1 };
                Native.SHAppBarMessage(2, ref d); // ABM_QUERYPOS
                Native.SHAppBarMessage(3, ref d); // ABM_SETPOS
                Native.SHAppBarMessage(1, ref d); // ABM_REMOVE
            });
        }

        public void Unreserve()
        {
            if (reserved == 0) return;
            var d = new APPBARDATA { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(APPBARDATA)), hWnd = Handle };
            TrayService.Aside(() => Native.SHAppBarMessage(1, ref d)); // ABM_REMOVE
            reserved = 0;
        }
    }

}
