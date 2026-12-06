// Now Bar (Samsung One UI 8 style, inside the menu bar; no fake notch): a small capsule showing what's going on:
// music (album art, moving bars), a timer (countdown), charging (bolt, progress to the limit), the file shelf,
// your next meeting (Calendar.cs), a Bluetooth device that just connected and downloads (Downloads.cs). Several at once: the newest shows, small dots for the rest, scroll on it to switch; something new
// briefly widens it, then it settles. Click: the capsule itself grows into a glass card under the bar (one spring
// for size and corner radius, content cross-fading) with full controls. The card's backdrop is read once before
// the morph, so nothing re-captures while it moves.
// File shelf: drop files on the menu bar and they wait in the Now Bar (only their paths: nothing is moved or copied
// until you drag them out somewhere); drag one out of the card into any window or folder, or x it away.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows;
using System.Text.RegularExpressions;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class NowBar
    {
        public readonly Border Capsule = new Border { Height = 26, CornerRadius = new CornerRadius(13), Padding = new Thickness(5, 0, 11, 0), Margin = new Thickness(3, 0, 5, 0), VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Hand, Visibility = Visibility.Collapsed, ClipToBounds = true };
        readonly TextBlock icon = new TextBlock { FontFamily = Dropdown.Icons, FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
        readonly TextBlock text = new TextBlock { FontFamily = Theme.Text, FontSize = 12, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 1), TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 210 };
        readonly Bars bars = new Bars(5) { Width = 20, Height = 12, Margin = new Thickness(12, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly Border cover = new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(9), VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed }; // the song's album art
        readonly StackPanel dots = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(7, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly Border progress = new Border { Height = 2, CornerRadius = new CornerRadius(1), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 2) };
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) }, settle = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2.5) };
        readonly List<string> order = new List<string>(); // active activities, newest first
        public static readonly List<string> Shelf = new List<string>();
        static readonly Dictionary<string, DateTime> shelvedAt = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase); // files leave the shelf after a day
        internal string btName; internal int btLevel; DateTime btUntil; // the device that just connected (shown for 6 s)
        internal string rainText; DateTime rainUntil; // rain on its way (the weather widget; shown for 8 s)
        string calShown; // the meeting (and whether it started) last brought to the front
        bool peeking, dropHint;
        string lastTrack;
        bool wasCharging;
        HashSet<string> dlSeen = new HashSet<string>();
        NowCard card;
        public static NowBar Current;

        public NowBar()
        {
            Current = this;
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            icon.Foreground = Theme.Primary; text.Foreground = Theme.Primary; progress.Background = Theme.Primary;
            icon.Margin = new Thickness(4, 0, 0, 0);
            row.Children.Add(cover); row.Children.Add(icon); row.Children.Add(text); row.Children.Add(bars); row.Children.Add(dots);
            var g = new Grid();
            g.Children.Add(row);
            g.Children.Add(progress);
            Capsule.Child = g;
            Capsule.Background = Theme.FillHover;
            Capsule.MouseLeftButtonUp += (s, e) => { Open(); e.Handled = true; };
            Capsule.MouseWheel += (s, e) => { Switch(e.Delta < 0 ? 1 : -1); e.Handled = true; };
            tick.Tick += (s, e) => Update();
            settle.Tick += (s, e) => { settle.Stop(); peeking = false; Update(); };
            Media.Changed += () =>
            {
                string track = Media.Has ? Media.Title + "|" + Media.Artist : null;
                if (track != null && track != lastTrack && Media.Playing) Event("music"); // a new song: brief widen
                lastTrack = track;
                Update();
            };
            Countdown.Changed += () => { if (Countdown.Running && !order.Contains("timer")) Event("timer"); else Update(); };
            Downloads.Changed += () =>
            {
                // A new download, or one that just finished: brief widen ("Done" shows ~8 s, then it goes away)
                var now = new HashSet<string>(Downloads.List.Select(d => d.Key + d.Finished));
                bool fresh = now.Any(k => !dlSeen.Contains(k));
                dlSeen = now;
                if (fresh) Event("download"); else Update();
            };
            Downloads.Start();
            Update();
            tick.Start();
        }

        // ---------------------------------------------------------- which activities are on

        bool Active(string kind)
        {
            switch (kind)
            {
                case "music": return Media.Has;
                case "timer": return Countdown.Running;
                case "charging": return Charging() != null;
                case "shelf":
                    if (Shelf.Count > 0) Shelf.RemoveAll(f => { DateTime t; return shelvedAt.TryGetValue(f, out t) && DateTime.UtcNow - t > TimeSpan.FromDays(1); });
                    return Shelf.Count > 0;
                case "calendar": return Calendar.Next != null;
                case "bluetooth": return DateTime.UtcNow < btUntil;
                case "rain": return DateTime.UtcNow < rainUntil;
                case "download": return Downloads.List.Count > 0;
            }
            return false;
        }

        // Charging details while charging: (percent, limit, time to the limit or null). Held at the limit isn't an
        // activity (on the charger all day it would never go away); the battery menu and the card say "on hold".
        static Tuple<int, int, TimeSpan?> chargeInfo;
        static DateTime chargeRead;
        static Tuple<int, int, TimeSpan?> Charging()
        {
            if ((DateTime.UtcNow - chargeRead).TotalSeconds < 20) return chargeInfo;
            chargeRead = DateTime.UtcNow;
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            bool charging = (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0;
            int pct = (int)Math.Round(ps.BatteryLifePercent * 100), limit = Charge.Limit();
            chargeInfo = plugged && charging ? Tuple.Create(pct, limit, Charge.ToLimit(limit)) : null;
            return chargeInfo;
        }

        // Something happened: that activity comes to the front and the capsule widens for a moment
        public void Event(string kind)
        {
            order.Remove(kind);
            order.Insert(0, kind);
            peeking = true;
            settle.Stop(); settle.Start();
            Update();
        }

        void Switch(int step)
        {
            if (order.Count < 2) return;
            string first = order[0];
            if (step > 0) { order.RemoveAt(0); order.Add(first); }
            else { string last = order[order.Count - 1]; order.RemoveAt(order.Count - 1); order.Insert(0, last); }
            Update();
            if (card != null) card.Show(order[0]);
        }

        public void CapsuleWheel(int delta) { Switch(delta < 0 ? 1 : -1); }

        // A device just connected (Bluetooth.Watch): its name and battery for a few seconds
        public void Connected(string name, int level)
        {
            btName = name; btLevel = level; btUntil = DateTime.UtcNow.AddSeconds(6);
            Event("bluetooth");
        }

        // Rain is about to start (WeatherWidget, once per rain spell)
        public void Rain(string text)
        {
            rainText = text; rainUntil = DateTime.UtcNow.AddSeconds(8);
            Event("rain");
        }

        public void Update()
        {
            // A meeting comes to the front 10 minutes before it starts, and again when it starts
            Calendar.Event meeting = Calendar.Next;
            string ck = meeting != null ? meeting.Uid + meeting.Start.Ticks + (meeting.Start <= DateTime.Now ? "+" : "") : null;
            if (ck != calShown) { calShown = ck; if (ck != null) { Event("calendar"); return; } }
            foreach (string k in new[] { "music", "timer", "charging", "shelf", "calendar", "bluetooth", "rain", "download" })
            {
                bool on = Active(k);
                if (on && !order.Contains(k)) { order.Add(k); if (k == "charging" && !wasCharging) { wasCharging = true; Event(k); return; } }
                if (!on) { order.Remove(k); if (k == "charging") wasCharging = false; }
            }
            if (dropHint) { Show("\uE7B8", "Drop to keep on the shelf", -1, false); return; }
            if (order.Count == 0) { Hide(); return; }
            string kind = order[0];
            switch (kind)
            {
                case "music":
                    double frac = Media.Duration.TotalSeconds > 0 ? Media.Position.TotalSeconds / Media.Duration.TotalSeconds : -1;
                    Show(Media.Playing ? "\uE8D6" : "\uE769", peeking ? Media.Title + (Media.Artist != null ? " · " + Media.Artist : "") : Short(Media.Title, 18), frac, true); // (bars lie flat while paused)
                    break;
                case "timer":
                    Show("\uE916", (Countdown.Paused ? "Paused  " : "") + Countdown.Text(Countdown.Left), 1 - Countdown.Left.TotalSeconds / Math.Max(1, Countdown.Total.TotalSeconds), false);
                    break;
                case "charging":
                    var c = Charging();
                    if (c == null) break;
                    string t = c.Item3 != null ? Charge.Short(c.Item3.Value) + " to " + c.Item2 + "%" : c.Item1 + "%";
                    Show("\uE945", peeking ? t : c.Item1 + "%", Math.Min(1, c.Item1 / (double)c.Item2), false);
                    break;
                case "shelf":
                    Show("\uE7B8", Shelf.Count + (Shelf.Count == 1 ? " file" : " files"), -1, false);
                    break;
                case "calendar":
                    if (meeting == null) break;
                    Show("\uE787", (peeking ? meeting.Title : Short(meeting.Title, 16)) + "  ·  " + Calendar.When(meeting), -1, false);
                    break;
                case "bluetooth":
                    Show(btName == "Controller" ? "\uE7FC" : "\uE7F6", btName + (btLevel >= 0 ? "  ·  " + btLevel + "%" : ""), -1, false);
                    break;
                case "rain":
                    Show("\u2614", rainText, -1, false);
                    break;
                case "download": // the biggest (or the one just done), "+2" for the others
                    Downloads.Item d = Downloads.List[0];
                    string more = Downloads.List.Count > 1 ? "  +" + (Downloads.List.Count - 1) : "";
                    if (d.Finished) Show("\ue73e", "Done  \u00b7  " + (peeking ? d.Name : Short(d.Name, 18)) + more, -1, false);
                    else Show("\ue896", (peeking ? d.Name : Short(d.Name, 18)) + "  \u00b7  " + (d.Frac >= 0 ? (int)(d.Frac * 100) + "%" : d.Done > 0 ? Downloads.Size(d.Done) : d.Source) + more, d.Frac, false);
                    break;
            }
            if (dots.Children.Count != order.Count - 1) // (only when the number changes, not every tick)
            {
                dots.Children.Clear();
                for (int i = 1; i < order.Count; i++) dots.Children.Add(new Ellipse { Width = 4, Height = 4, Margin = new Thickness(1.5, 0, 1.5, 0), Fill = Theme.Secondary });
            }
        }

        static string Short(string s, int n) { return s == null ? "" : s.Length > n ? s.Substring(0, n - 1) + "…" : s; }

        ImageSource shownCover;
        static readonly FontFamily Symbols = new FontFamily("Segoe UI Symbol");

        void Show(string glyph, string label, double frac, bool music)
        {
            icon.Text = glyph;
            icon.FontFamily = glyph.Length > 0 && glyph[0] < '\uE000' ? Symbols : Dropdown.Icons; // the icon fonts have no umbrella
            // Music: the album art instead of an icon (when the app gives one)
            bool art = music && Media.Art != null;
            if (art && shownCover != Media.Art) { shownCover = Media.Art; cover.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill }; }
            cover.Visibility = art ? Visibility.Visible : Visibility.Collapsed;
            icon.Visibility = art ? Visibility.Collapsed : Visibility.Visible;
            if (text.Text != label) GrowTo(() => text.Text = label);
            bars.Visibility = music ? Visibility.Visible : Visibility.Collapsed;
            bool line = frac >= 0 && !music;
            progress.Visibility = line ? Visibility.Visible : Visibility.Collapsed;
            if (line) progress.Width = Math.Max(2, (Capsule.ActualWidth - 16) * Math.Max(0, Math.Min(1, frac)));
            if (Capsule.Visibility != Visibility.Visible) { Capsule.Visibility = Visibility.Visible; Capsule.Opacity = 0; GlassWindow.Fade(Capsule, 1, 220); }
        }

        void Hide() { Capsule.Visibility = Visibility.Collapsed; if (card != null) card.Collapse(); }

        // Width changes glide instead of jumping (the bar's other icons slide along)
        void GrowTo(Action change)
        {
            double from = Capsule.ActualWidth;
            change();
            if (from <= 0 || Capsule.Visibility != Visibility.Visible) return;
            Capsule.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            double to = Capsule.DesiredSize.Width - Capsule.Margin.Left - Capsule.Margin.Right;
            var a = new DoubleAnimation(from, to, TimeSpan.FromMilliseconds(320)) { EasingFunction = new Spring() };
            a.Completed += (s, e) => { Capsule.BeginAnimation(FrameworkElement.WidthProperty, null); Capsule.Width = double.NaN; };
            Capsule.BeginAnimation(FrameworkElement.WidthProperty, a);
        }

        // ---------------------------------------------------------- card

        public void CloseCard() { if (card != null) card.Collapse(); }

        void Open()
        {
            if (card != null) { card.Collapse(); return; } // the pill again: closes it
            if (order.Count == 0) return;
            Rect at = Rect(); // the capsule on screen, in WPF units
            card = new NowCard(this, at, order[0]);
            card.Closed += (s, e) => { card = null; GlassWindow.Fade(Capsule, 1, 160); };
            card.Show();
        }

        public void OpenForShot(string kind) { if (card != null) card.Close(); if (kind != null) Event(kind); Open(); } // --shot

        public Rect Rect()
        {
            Point p = Capsule.PointToScreen(new Point(0, 0));
            double dpi = MenuBar.Current.Dpi;
            return new Rect(p.X / dpi, p.Y / dpi, Capsule.ActualWidth, Capsule.ActualHeight);
        }

        public void CapsuleBack() { GlassWindow.Fade(Capsule, 1, 160); }

        // ---------------------------------------------------------- shelf: files dropped on the menu bar

        public void Drop(List<string> files)
        {
            dropHint = false;
            foreach (string f in files) { if (!Shelf.Contains(f, StringComparer.OrdinalIgnoreCase)) Shelf.Add(f); shelvedAt[f] = DateTime.UtcNow; }
            Event("shelf");
        }

        // While a file is dragged over the bar (Windows tells an admin window nothing until the drop), the capsule says where to drop
        public void DragOver(bool over)
        {
            if (over == dropHint) return;
            dropHint = over;
            if (over) Capsule.Visibility = Visibility.Visible;
            Update();
        }
    }

    // ---------------------------------------------------------------- the card that grows out of the capsule

    public class NowCard : GlassWindow
    {
        readonly NowBar bar;
        readonly Rect from; // the capsule, in this window's Root coordinates
        readonly double capTop, rootW; // the capsule's top on screen; the window's inner width
        Rect shape, target, start;
        double radius, radiusFrom, radiusTo;
        DateTime began;
        bool closing, morphing;
        readonly Grid content = new Grid();
        readonly DispatcherTimer live = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
        Action refresh = () => { };
        const double W = 360, MaxH = 330, Gap = 6;

        public NowCard(NowBar bar, Rect capsule, string kind)
        {
            this.bar = bar;
            Topmost = true;
            CustomShape = true;
            CaptureOnce = true; // (it re-read its glass after opening and whenever its height changed: the card flickered)
            CaptureHeight = MaxH + MenuBar.BarHeight + 2 * Shadow; // (read at the tallest the card can get)
            PassOutside = true; // (its window reaches up over the menu bar, so the card can grow out of the pill)
            Milk = -0.45; // darker frost than menus: white text stays readable over bright pages
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            // Window: from the capsule's top down to the tallest card, wide enough for the card (and the capsule)
            double sw = SystemParameters.PrimaryScreenWidth;
            double left = Math.Max(8, Math.Min(sw - W - 8, capsule.Left + capsule.Width / 2 - W / 2));
            left = Math.Min(left, capsule.Left);
            double right = Math.Max(left + W, capsule.Right);
            GlassWidth = right - left;
            Root.Height = MaxH + MenuBar.BarHeight; // (made exactly as tall as the card below, once it's filled)
            Height = Root.Height + 2 * Shadow;
            Left = left - Shadow;
            Top = capsule.Top - Shadow;
            from = new Rect(capsule.Left - left, 0, capsule.Width, capsule.Height);
            capTop = capsule.Top;
            rootW = right - left;
            shape = start = from;
            radius = radiusFrom = capsule.Height / 2;
            Root.Children.Add(content);
            content.VerticalAlignment = VerticalAlignment.Top;
            content.HorizontalAlignment = HorizontalAlignment.Left;
            content.Opacity = 0;
            Show(kind);
            Fit(Target().Bottom);
            Loaded += (s, e) => Begin(Target(), 24); // (the base class read the backdrop first: nothing re-reads it while it moves)
            Deactivated += (s, e) => Dispatcher.BeginInvoke(new Action(() =>
            {
                if (!GlassMenu.IsOpen) { Collapse(); return; }
                // Its own right-click menu took the focus: stay open; when that menu closes, take it back (or close if
                // you clicked away into another app)
                Action back = null;
                back = () =>
                {
                    GlassMenu.MenuClosed -= back;
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (closing) return;
                        int pid; Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
                        if (pid == System.Diagnostics.Process.GetCurrentProcess().Id) Activate(); else Collapse();
                    }), DispatcherPriority.Input);
                };
                GlassMenu.MenuClosed += back;
            }), DispatcherPriority.Input);
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Collapse(); };
            MouseWheel += (s, e) => bar.CapsuleWheel(e.Delta);
            live.Tick += (s, e) =>
            {
                refresh();
                // The card's content grew or shrank (lyrics arrived, a file left the shelf): reshape to it
                if (closing) return;
                Rect t = Target();
                if (!morphing && Math.Abs(t.Height - target.Height) > 6) { Fit(t.Bottom); Begin(t, 24); }
            };
            Closed += (s, e) => { live.Stop(); CompositionTarget.Rendering -= Frame; };
            ContentRendered += (s, e) =>
            {
                Native.keybd_event(0x12, 0, 0, UIntPtr.Zero); // Alt tap: Glass may take the foreground (for Esc and click-away)
                Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
                Native.SetForegroundWindow(Handle);
                Activate();
            };
        }

        protected override Rect HitArea { get { return shape; } }

        // The card's final place: under the bar, centred under the capsule (in Root coordinates)
        // The window is only as tall as the card (empty window below it showed a dark patch and caught clicks);
        // it grows first when the card needs more room
        void Fit(double bottom)
        {
            double h = Math.Ceiling(bottom) + 6;
            if (Math.Abs(Root.Height - h) < 1) return;
            if (h < Root.Height && morphing) return; // shrink only once the card is still (it may be shrinking into this space)
            Root.Height = h;
            Height = h + 2 * Shadow;
        }

        Rect Target()
        {
            content.Measure(new Size(W, double.PositiveInfinity));
            double h = Math.Min(MaxH, content.DesiredSize.Height);
            double x = Math.Max(0, Math.Min(rootW - W, from.Left + from.Width / 2 - W / 2));
            return new Rect(x, MenuBar.BarHeight + Gap - capTop, W, h); // just under the bar
        }

        // Fills the card for an activity (switching while open cross-fades and re-shapes)
        public void Show(string kind)
        {
            UIElement body;
            switch (kind)
            {
                case "music": body = MusicCard(); break;
                case "timer": body = TimerCard(); break;
                case "charging": body = ChargeCard(); break;
                case "calendar": body = CalendarCard(); break;
                case "bluetooth": body = BluetoothCard(); break;
                case "rain": body = RainCard(); break;
                case "download": body = DownloadsCard(); break;
                default: body = ShelfCard(); break;
            }
            var wrap = new Border { Width = W, Padding = new Thickness(16, 14, 16, 14), Child = body };
            content.Children.Clear();
            content.Children.Add(wrap);
            live.Start();
            refresh();
            if (IsLoaded && !closing) { content.Opacity = 0; Rect t = Target(); Fit(t.Bottom); Begin(t, 24); }
        }

        // ---------------------------------------------------------- the morph: one spring for size, place and corners

        void Begin(Rect to, double r)
        {
            start = shape; target = to; radiusFrom = radius; radiusTo = r;
            began = DateTime.UtcNow;
            morphing = true;
            CompositionTarget.Rendering -= Frame;
            CompositionTarget.Rendering += Frame;
        }

        public void Collapse()
        {
            if (closing) return;
            closing = true;
            live.Stop();
            Begin(from, from.Height / 2); // back into the capsule
        }

        void Frame(object s, EventArgs e)
        {
            double ms = (DateTime.UtcNow - began).TotalMilliseconds, dur = closing ? 300 : 460;
            double t = Math.Min(1, ms / dur);
            double p = closing ? 1 - Math.Pow(1 - t, 3) : new Spring().Ease(t); // opening springs (a hint of overshoot); closing eases in
            shape = new Rect(Lerp(start.Left, target.Left, p), Lerp(start.Top, target.Top, p), Math.Max(1, Lerp(start.Width, target.Width, p)), Math.Max(1, Lerp(start.Height, target.Height, p)));
            radius = Lerp(radiusFrom, radiusTo, Math.Min(1, p));
            PlaceGlassAt(shape, radius);
            content.Clip = new RectangleGeometry(new Rect(shape.Left - target.Left, shape.Top - target.Top, shape.Width, shape.Height), radius, radius);
            content.Margin = new Thickness(target.Left, target.Top, 0, 0);
            // Content: fades in once the card is half open; out quickly when closing
            content.Opacity = closing ? Math.Max(0, 1 - t * 2.5) : Math.Max(0, Math.Min(1, (t - 0.25) / 0.45));
            if (t < 1) return;
            CompositionTarget.Rendering -= Frame;
            morphing = false;
            if (!closing) Fit(target.Bottom); // a card that shrank: the window follows
            if (closing) { bar.CapsuleBack(); Close(); }
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }

        // ---------------------------------------------------------- the four cards

        UIElement MusicCard()
        {
            var col = new StackPanel();
            var top = new DockPanel();
            var art = new Border { Width = 64, Height = 64, CornerRadius = new CornerRadius(10), Background = Theme.Fill, Margin = new Thickness(0, 0, 12, 0) };
            DockPanel.SetDock(art, System.Windows.Controls.Dock.Left);
            top.Children.Add(art);
            var viz = new Bars(12, 20) { Width = 54, Height = 26, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 0) };
            DockPanel.SetDock(viz, System.Windows.Controls.Dock.Right);
            top.Children.Add(viz);
            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var title = Dropdown.Text("", 15, Theme.Primary, true);
            var artist = Dropdown.Text("", 12.5, Theme.Secondary, false);
            var player = new Border { Margin = new Thickness(-6, 6, 0, 0), HorizontalAlignment = HorizontalAlignment.Left }; // the app playing it (a click opens it)
            names.Children.Add(title); names.Children.Add(artist); names.Children.Add(player);
            top.Children.Add(names);
            col.Children.Add(top);
            // Scrub bar: drag or click to jump in the song
            var track = new Grid { Height = 14, Margin = new Thickness(0, 12, 0, 0), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            track.Children.Add(new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.FillHover });
            var fill = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.Primary, HorizontalAlignment = HorizontalAlignment.Left };
            track.Children.Add(fill);
            Action<double> seek = x => { if (Media.Duration.TotalSeconds > 0) Media.Seek(TimeSpan.FromSeconds(Media.Duration.TotalSeconds * Math.Max(0, Math.Min(1, x / track.ActualWidth)))); };
            track.MouseLeftButtonDown += (s, e) => { track.CaptureMouse(); seek(e.GetPosition(track).X); };
            track.MouseMove += (s, e) => { if (track.IsMouseCaptured) seek(e.GetPosition(track).X); };
            track.MouseLeftButtonUp += (s, e) => track.ReleaseMouseCapture();
            col.Children.Add(track);
            var times = new DockPanel();
            var at = Dropdown.Text("", 11, Theme.Secondary, false);
            var left = Dropdown.Text("", 11, Theme.Secondary, false);
            DockPanel.SetDock(left, System.Windows.Controls.Dock.Right);
            times.Children.Add(left); times.Children.Add(at);
            col.Children.Add(times);
            var controls = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 4, 0, 0) };
            controls.Children.Add(Button("\uE892", 15, Media.Previous));
            var play = Button("\uE768", 20, Media.Toggle);
            controls.Children.Add(play);
            controls.Children.Add(Button("\uE893", 15, Media.Next));
            col.Children.Add(controls);
            // Sleep timer: tap to cycle Off -> 15 -> 30 -> 60 min; the music pauses when it runs out
            var sleep = Pill("", () => { SleepTimer.Next(); });
            sleep.HorizontalAlignment = HorizontalAlignment.Center;
            sleep.Margin = new Thickness(0, 2, 0, 0);
            col.Children.Add(sleep);
            // Lyrics, Apple Music style (LyricReel, below)
            var reel = new LyricReel { Margin = new Thickness(0, 10, 0, 0) };
            col.Children.Add(reel);
            string shownArt = null, shownApp = "";
            refresh = () =>
            {
                if (Media.App != shownApp) { shownApp = Media.App; AppEntry a = SourceApp(Media.App, null); player.Child = a == null ? null : AppChip(a, a.Name, null); }
                title.Text = Media.Title ?? "";
                artist.Text = Media.Artist ?? "";
                if (Media.Art != null && shownArt != Media.Title) { shownArt = Media.Title; art.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill }; }
                ((TextBlock)play.Child).Text = Media.Playing ? "\uE769" : "\uE768";
                string st = SleepTimer.Label();
                if (((TextBlock)sleep.Child).Text != st) ((TextBlock)sleep.Child).Text = st;
                TimeSpan p = Media.Position, d = Media.Duration;
                fill.Width = d.TotalSeconds > 0 && track.ActualWidth > 0 ? track.ActualWidth * p.TotalSeconds / d.TotalSeconds : 0;
                at.Text = Clock(p);
                left.Text = d > TimeSpan.Zero ? "-" + Clock(d - p) : "";
                reel.Tick(p);
            };
            return col;
        }

        UIElement TimerCard()
        {
            var col = new StackPanel();
            var big = new TextBlock { FontFamily = Theme.Display, FontSize = 40, FontWeight = FontWeights.Light, Foreground = Theme.Primary };
            col.Children.Add(big);
            var bar = Progress();
            col.Children.Add(bar.Item1);
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-6, 8, 0, 0) };
            var pause = Pill("", () => Countdown.Pause(!Countdown.Paused));
            row.Children.Add(pause);
            row.Children.Add(Pill("+1 min", () => Countdown.Add(TimeSpan.FromMinutes(1))));
            row.Children.Add(Pill("Stop", () => { Countdown.Cancel(); Collapse(); }));
            col.Children.Add(row);
            refresh = () =>
            {
                big.Text = Countdown.Text(Countdown.Left);
                bar.Item2(1 - Countdown.Left.TotalSeconds / Math.Max(1, Countdown.Total.TotalSeconds));
                ((TextBlock)pause.Child).Text = Countdown.Paused ? "Resume" : "Pause";
            };
            return col;
        }

        UIElement ChargeCard()
        {
            var col = new StackPanel();
            var big = new TextBlock { FontFamily = Theme.Display, FontSize = 36, FontWeight = FontWeights.Light, Foreground = Theme.Primary };
            var line = Dropdown.Text("", 13, Theme.Secondary, false);
            col.Children.Add(big);
            col.Children.Add(line);
            var bar = Progress();
            col.Children.Add(bar.Item1);
            var link = Pill("Battery settings", () => { Collapse(); Catalog.Open("ms-settings:batterysaver"); });
            link.HorizontalAlignment = HorizontalAlignment.Left;
            link.Margin = new Thickness(-6, 8, 0, 0);
            col.Children.Add(link);
            refresh = () =>
            {
                var ps = System.Windows.Forms.SystemInformation.PowerStatus;
                int pct = (int)Math.Round(ps.BatteryLifePercent * 100), limit = Charge.Limit();
                bool charging = (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0;
                big.Text = pct + "%";
                line.Text = Charge.Status(pct, charging);
                bar.Item2(Math.Min(1, pct / (double)limit));
            };
            return col;
        }

        UIElement ShelfCard()
        {
            var col = new StackPanel();
            var head = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
            var clear = Pill("Clear", () => { NowBar.Shelf.Clear(); bar.Update(); Collapse(); });
            DockPanel.SetDock(clear, System.Windows.Controls.Dock.Right);
            head.Children.Add(clear);
            head.Children.Add(Dropdown.Text("Shelf", 14, Theme.Primary, true));
            col.Children.Add(head);
            var hint = Dropdown.Text("Drag a file out to drop it anywhere. Nothing is moved until you do. Files leave the shelf after a day.", 11.5, Theme.Secondary, false);
            hint.TextWrapping = TextWrapping.Wrap;
            col.Children.Add(hint);
            foreach (string f in NowBar.Shelf.ToList())
            {
                string path = f;
                var row = new DockPanel { Margin = new Thickness(0, 6, 0, 0), Background = Brushes.Transparent, Cursor = Cursors.SizeAll, ToolTip = path };
                var x = Pill("\uE711", () => { NowBar.Shelf.Remove(path); bar.Update(); if (NowBar.Shelf.Count == 0) Collapse(); else Show("shelf"); });
                ((TextBlock)x.Child).FontFamily = Dropdown.Icons;
                DockPanel.SetDock(x, System.Windows.Controls.Dock.Right);
                row.Children.Add(x);
                var img = new Image { Width = 28, Height = 28, Source = Icons.Get(path, 56), Margin = new Thickness(0, 0, 10, 0) };
                DockPanel.SetDock(img, System.Windows.Controls.Dock.Left);
                row.Children.Add(img);
                row.Children.Add(Dropdown.Text(System.IO.Path.GetFileName(path), 13, File.Exists(path) || Directory.Exists(path) ? Theme.Primary : Theme.Faint, false));
                Point down = new Point(double.NaN, 0);
                row.MouseLeftButtonDown += (s, e) => down = e.GetPosition(this);
                row.MouseMove += (s, e) =>
                {
                    if (double.IsNaN(down.X) || e.LeftButton != MouseButtonState.Pressed || (e.GetPosition(this) - down).Length < 5) return;
                    down.X = double.NaN;
                    // (done by a helper running as you: Windows won't let an admin window drag into normal apps)
                    DragOut.Start(new[] { path }, dropped => { if (dropped) { NowBar.Shelf.Remove(path); bar.Update(); if (NowBar.Shelf.Count == 0) Collapse(); else if (!closing) Show("shelf"); } }); // dropped: off the shelf
                };
                row.MouseRightButtonUp += (s, e) =>
                {
                    e.Handled = true;
                    POINT p; Native.GetCursorPos(out p);
                    GlassMenu.Show(new List<GlassMenu.Row>
                    {
                        new GlassMenu.Row("Open", () => Catalog.Open(path)),
                        new GlassMenu.Row("Show in Folder", () => Search.Reveal(new Hit { File = path })),
                        new GlassMenu.Row("Copy (then paste anywhere)", () => { var l = new System.Collections.Specialized.StringCollection(); l.Add(path); Clipboard.SetFileDropList(l); }),
                        new GlassMenu.Row("Remove from Shelf", () => { NowBar.Shelf.Remove(path); bar.Update(); }),
                    }, new Point(p.X / Dpi, p.Y / Dpi), false, true);
                };
                row.MouseLeftButtonUp += (s, e) => down.X = double.NaN;
                col.Children.Add(row);
            }
            refresh = () => { };
            return col;
        }

        UIElement CalendarCard()
        {
            var col = new StackPanel();
            Calendar.Event ev = Calendar.Next;
            var title = Dropdown.Text("", 15, Theme.Primary, true);
            title.TextWrapping = TextWrapping.Wrap;
            title.MaxHeight = 40;
            var when = Dropdown.Text("", 12.5, Theme.Secondary, false);
            col.Children.Add(title);
            col.Children.Add(when);
            if (ev != null && ev.Location.Length > 0 && ev.Location != ev.Link)
            {
                var place = Dropdown.Text(ev.Location, 12, Theme.Secondary, false);
                place.TextTrimming = TextTrimming.CharacterEllipsis;
                place.Margin = new Thickness(0, 2, 0, 0);
                col.Children.Add(place);
            }
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-6, 10, 0, 0) };
            if (ev != null && ev.Link != null)
            {
                string link = ev.Link;
                var join = Pill("Join", () => { Collapse(); Catalog.Open(link); }, Theme.Accent);
                ((TextBlock)join.Child).Foreground = Brushes.White;
                row.Children.Add(join);
            }
            row.Children.Add(Pill("Dismiss", () => { Calendar.Event now = Calendar.Next; if (now != null) Calendar.Dismiss(now); bar.Update(); Collapse(); }));
            col.Children.Add(row);
            refresh = () =>
            {
                Calendar.Event e = Calendar.Next;
                if (e == null) return;
                title.Text = e.Title;
                when.Text = e.Start.ToString("t", CultureInfo.CurrentCulture) + " – " + e.End.ToString("t", CultureInfo.CurrentCulture) + "  ·  " + Calendar.When(e);
            };
            return col;
        }

        UIElement BluetoothCard()
        {
            var col = new StackPanel();
            int level = bar.btLevel;
            col.Children.Add(Dropdown.Text(bar.btName ?? "", 15, Theme.Primary, true));
            col.Children.Add(Dropdown.Text("Connected" + (level >= 0 ? "  ·  battery " + level + "%" : ""), 12.5, Theme.Secondary, false));
            refresh = () => { };
            if (level >= 0)
            {
                var b = Progress();
                col.Children.Add(b.Item1);
                refresh = () => b.Item2(level / 100.0);
            }
            var link = Pill("Bluetooth settings", () => { Collapse(); Catalog.Open("ms-settings:bluetooth"); });
            link.HorizontalAlignment = HorizontalAlignment.Left;
            link.Margin = new Thickness(-6, 8, 0, 0);
            col.Children.Add(link);
            return col;
        }

        UIElement RainCard()
        {
            var col = new StackPanel();
            col.Children.Add(Dropdown.Text(bar.rainText ?? "", 15, Theme.Primary, true));
            col.Children.Add(Dropdown.Text(Settings.Get("weather_city", "") + "  ·  take an umbrella", 12.5, Theme.Secondary, false));
            var link = Pill("Open Weather", () => { Collapse(); Catalog.Open("msnweather:"); });
            link.HorizontalAlignment = HorizontalAlignment.Left;
            link.Margin = new Thickness(-6, 8, 0, 0);
            col.Children.Add(link);
            refresh = () => { };
            return col;
        }

        // Each download: name, "Steam · 42% · 3.1 MB/s · 2 min left", a progress bar; finished files: Open, Show in Folder
        UIElement DownloadsCard()
        {
            var col = new StackPanel();
            col.Children.Add(Dropdown.Text("Downloads", 14, Theme.Primary, true));
            List<Downloads.Item> list = Downloads.List.Take(5).ToList(); // (the card has room for about five)
            Func<List<Downloads.Item>, string> keys = l => string.Join("|", l.Take(5).Select(x => x.Key + x.Finished));
            string built = keys(list);
            var rows = new Dictionary<string, Action<Downloads.Item>>();
            foreach (Downloads.Item d in list)
            {
                var item = new StackPanel { Margin = new Thickness(0, 10, 0, 0) };
                var name = Dropdown.Text(d.Name ?? "", 13, Theme.Primary, true);
                name.TextTrimming = TextTrimming.CharacterEllipsis;
                var line = Dropdown.Text("", 11.5, Theme.Secondary, false);
                item.Children.Add(name); item.Children.Add(line);
                var p = Progress();
                p.Item1.Margin = new Thickness(0, 6, 0, 0);
                item.Children.Add(p.Item1);
                var buttons = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-6, 6, 0, 0) };
                if (d.Finished && d.Path != null)
                {
                    string path = d.Path;
                    buttons.Children.Add(Pill("Open", () => { Collapse(); Catalog.Open(path); }));
                    buttons.Children.Add(Pill("Show in Folder", () => { Collapse(); Search.Reveal(new Hit { File = path }); }));
                }
                // the app doing the download (Steam and the Store open on their downloads page)
                AppEntry from = SourceApp(null, d.Source == "Epic Games" ? "Epic Games Launcher" : d.Source == "FDM" ? "Free Download Manager" : d.Source);
                if (from != null) buttons.Children.Add(AppChip(from, "Open " + from.Name,
                    d.Source == "Steam" ? "steam://open/downloads" : d.Source == "Microsoft Store" ? "ms-windows-store://downloadsandupdates" : null));
                if (buttons.Children.Count > 0) item.Children.Add(buttons);
                rows[d.Key + d.Finished] = x =>
                {
                    line.Text = Downloads.Describe(x);
                    p.Item1.Visibility = x.Frac >= 0 && !x.Finished ? Visibility.Visible : Visibility.Collapsed;
                    p.Item2(x.Frac);
                };
                col.Children.Add(item);
            }
            refresh = () =>
            {
                List<Downloads.Item> now = Downloads.List;
                if (now.Count == 0) { Collapse(); return; }
                if (keys(now) != built) { Show("download"); return; } // one started, finished or left: build it again
                foreach (Downloads.Item x in now.Take(5)) rows[x.Key + x.Finished](x);
            };
            return col;
        }

        // ---------------------------------------------------------- small parts

        static Border Button(string glyph, double size, Action run)
        {
            var b = Theme.Hover(new Border { Width = 40, Height = 36, CornerRadius = new CornerRadius(10), Child = Dropdown.Glyph(glyph, size, Theme.Primary), Cursor = Cursors.Hand }, Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) => { try { run(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
            return b;
        }

        static Border Pill(string label, Action run, Brush rest = null)
        {
            var b = Theme.Hover(new Border { Padding = new Thickness(12, 5, 12, 6), Margin = new Thickness(6, 0, 0, 0), CornerRadius = new CornerRadius(13), Child = Dropdown.Text(label, 12.5, Theme.Primary, true), Cursor = Cursors.Hand }, rest ?? Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { try { run(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
            return b;
        }

        // The app behind an activity, as its Start entry: by AUMID or exe name (a media session), else by its name
        static AppEntry SourceApp(string id, string name)
        {
            AppEntry a = id == null ? null : Catalog.Find(null, id) ??
                Catalog.Apps.FirstOrDefault(x => x.Exe != null && string.Equals(System.IO.Path.GetFileName(x.Exe), id, StringComparison.OrdinalIgnoreCase));
            return a ?? (name == null ? null : Catalog.Apps.FirstOrDefault(x => string.Equals(x.Name, name, StringComparison.OrdinalIgnoreCase)));
        }

        // "[icon] Spotify": the app doing this; a click opens it (or target, a page inside it)
        Border AppChip(AppEntry a, string label, string target)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(new Image { Width = 16, Height = 16, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 6, 0),
                Source = Glass.Icons.Get(a.Parsing, (int)Math.Ceiling(16 * Glass.App.SystemDpi)) });
            row.Children.Add(Dropdown.Text(label, 12.5, Theme.Primary, true));
            var b = Theme.Hover(new Border { Padding = new Thickness(10, 5, 12, 6), Margin = new Thickness(6, 0, 0, 0), CornerRadius = new CornerRadius(13), Child = row, Cursor = Cursors.Hand }, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; Collapse(); if (target != null) Catalog.Open(target); else Catalog.Launch(a); };
            return b;
        }

        static Tuple<FrameworkElement, Action<double>> Progress()
        {
            var g = new Grid { Height = 6, Margin = new Thickness(0, 10, 0, 0) };
            g.Children.Add(new Border { CornerRadius = new CornerRadius(3), Background = Theme.FillHover });
            var fill = new Border { CornerRadius = new CornerRadius(3), Background = Theme.Primary, HorizontalAlignment = HorizontalAlignment.Left };
            g.Children.Add(fill);
            return Tuple.Create((FrameworkElement)g, (Action<double>)(f => fill.Width = Math.Max(0, Math.Min(1, f)) * Math.Max(0, g.ActualWidth)));
        }

        static string Clock(TimeSpan t) { return (int)t.TotalMinutes + ":" + t.Seconds.ToString("00"); }

        // A new lyric line rises a few pixels into place while it fades in (instead of just swapping)
        public static void Glide(TextBlock t, string text)
        {
            if (t.Text == text) return;
            t.Text = text;
            var move = new TranslateTransform(0, 9);
            t.RenderTransform = move;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(9, 0, TimeSpan.FromMilliseconds(320)) { EasingFunction = ease });
            t.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(280)) { EasingFunction = ease });
        }
    }

    // ---------------------------------------------------------------- music bars (real spectrum, Spectrum.cs)

    public class Bars : FrameworkElement
    {
        readonly int n;
        readonly double[] shown; // what each bar shows now: eases toward the sound every frame, so motion is fluid
        bool on, waiting; // waiting: music plays but a game is in front (or the widget is covered): checked every 3 s
        readonly TimeSpan every;
        int ticks;
        public bool OnDesktop; // a desktop widget: also rests while windows cover it

        // fps: how often the bars redraw. Bars inside a see-through glass window (widget, card) cost far more per frame
        // than in the plain menu bar (Windows copies the whole window through the CPU each time), so those use fewer
        public Bars(int count, int fps = 30)
        {
            n = count;
            shown = new double[count];
            frames.Interval = every = TimeSpan.FromMilliseconds(1000.0 / fps);
            frames.Tick += (s, e) => { if (waiting || ++ticks % (fps * 3) == 0) Watch(); if (Step()) InvalidateVisual(); };
            IsVisibleChanged += (s, e) => Watch();
            Loaded += (s, e) => { Media.Changed -= Watch; Media.Changed += Watch; Watch(); };
            Unloaded += (s, e) => { Media.Changed -= Watch; frames.Stop(); if (on) { on = false; Spectrum.Use(false); } };
        }

        readonly DispatcherTimer frames = new DispatcherTimer();

        // Runs (and asks for sound data) only while showing, music plays and no game is in front; afterwards the bars settle
        // flat, then stop
        void Watch()
        {
            if (ArtColors.Get() != usedColors) InvalidateVisual(); // a new song's colours, even while the bars rest
            bool playing = IsVisible && Media.Playing;
            bool want = playing && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront() && !Covered();
            if (want != on) { on = want; Spectrum.Use(on); }
            waiting = playing && !want;
            if (want) frames.Interval = every;
            if (IsVisible) frames.Start();
        }

        bool Covered()
        {
            var w = OnDesktop && !Widgets.OnTop ? Window.GetWindow(this) as GlassWindow : null;
            RECT r;
            return w != null && Native.GetWindowRect(w.Handle, out r) && Dock.Covered(r);
        }

        // Each bar = the average of its group of bands (a few bars still show bass, mids and highs), eased toward it.
        // False once nothing moves (then it stops redrawing)
        bool Step()
        {
            bool moved = false;
            for (int i = 0; i < n; i++)
            {
                int a = i * Spectrum.Count / n, b = Math.Max(a + 1, (i + 1) * Spectrum.Count / n);
                double target = 0;
                if (on) { for (int k = a; k < b; k++) target += Spectrum.Bands[k]; target /= b - a; }
                double next = shown[i] + (target - shown[i]) * (target > shown[i] ? 0.55 : 0.25); // quick rise, gentle fall
                if (Math.Abs(next - shown[i]) > 0.004) moved = true;
                shown[i] = next;
            }
            if (!moved && !on) { if (waiting) frames.Interval = TimeSpan.FromSeconds(3); else frames.Stop(); }
            return moved;
        }

        Color[] usedColors;
        Brush[] fills; // each bar's colour: a blend across the two album colours (null: plain white / dark ink)

        protected override void OnRender(DrawingContext dc)
        {
            Color[] c = ArtColors.Get();
            if (c != usedColors)
            {
                usedColors = c;
                fills = c == null ? null : Enumerable.Range(0, n).Select(i => { var b = new SolidColorBrush(ArtColors.Blend(c[0], c[1], n > 1 ? i / (double)(n - 1) : 0)); b.Freeze(); return (Brush)b; }).ToArray();
            }
            double w = ActualWidth, h = ActualHeight, gap = Math.Max(1.5, w / n * 0.32), bw = (w - gap * (n - 1)) / n;
            for (int i = 0; i < n; i++)
            {
                double bh = Math.Max(bw, h * (0.15 + 0.85 * Math.Sqrt(Math.Max(0, shown[i])))); // sqrt: quieter parts still visible
                dc.DrawRoundedRectangle(fills != null ? fills[i] : Theme.Primary, null, new Rect(i * (bw + gap), (h - bh) / 2, bw, bh), bw / 2, bw / 2);
            }
        }
    }

    // ---------------------------------------------------------------- lyrics, Apple Music style

    // Every line of the song in a column that glides up as the song goes. The line being sung is bright and lights up
    // word by word (synced lyrics only time whole lines, so its words are spread over the line by their length); the
    // others are smaller, dimmer and soft-focused; three dots breathe through long instrumental parts. Double-click a
    // line to jump there; right-click to fix this song's timing (kept per song).
    public class LyricReel : Border
    {
        readonly StackPanel reel = new StackPanel();
        readonly TranslateTransform scroll = new TranslateTransform();
        readonly List<FrameworkElement> items = new List<FrameworkElement>(); // item 0: the intro (before the first line)
        readonly List<TimeSpan> starts = new List<TimeSpan>();
        readonly List<string> texts = new List<string>(); // "" = dots, or a short pause
        List<Lyrics.Line> built;
        int current = -1;
        const double Slot = 28; // where the sung line sits from the top (the line before shows above it)

        public LyricReel()
        {
            Height = 124;
            ClipToBounds = true;
            Background = Brushes.Transparent; // (right-click anywhere on it)
            reel.RenderTransform = scroll;
            // The column sits on a Canvas so it can run past the box: as a plain child, WPF cut it to the box's height
            // before the scroll moved it, so the lines vanished one by one as the song went on
            var stage = new Canvas();
            stage.Children.Add(reel);
            Child = stage;
            // (on a Canvas the column needs its width to wrap long lines; once known, the sung line is placed again)
            SizeChanged += (s, e) =>
            {
                if (Math.Abs(reel.Width - ActualWidth) < 0.5 || ActualWidth <= 0) return;
                reel.Width = ActualWidth;
                int c = current;
                current = -1;
                if (c >= 0) Land(c);
            };
            // (no fade mask at the edges: WPF sizes it to the whole scrolled column, which hid the lines; the lines
            // further away are dimmer instead)
            MouseRightButtonUp += (s, e) => { e.Handled = true; Timing(); };
        }

        // Called ~10x a second by the card with the song's position
        public void Tick(TimeSpan position)
        {
            List<Lyrics.Line> l = Lyrics.Current;
            if (l != built) Build(l);
            Visibility v = l == null ? Visibility.Collapsed : Visibility.Visible;
            if (Visibility != v) Visibility = v;
            if (l == null || items.Count == 0) return;
            TimeSpan t = position + Lyrics.Offset + TimeSpan.FromMilliseconds(250); // a hair early reads better
            int i = Lyrics.At(l, t) + 1;
            if (i != current && IsLoaded && reel.Width > 0) Land(i); // (before the card is laid out every height reads 0)
            TimeSpan next = i + 1 < starts.Count ? starts[i + 1] : starts[i] + TimeSpan.FromSeconds(5);
            double since = (t - starts[i]).TotalSeconds, gap = (next - starts[i]).TotalSeconds;
            var line = items[i] as TextBlock;
            if (line != null) Words(line, texts[i], since / Math.Max(0.3, Math.Min(gap, 0.9 + 0.075 * texts[i].Length)));
            var dots = items[i] as StackPanel;
            if (dots != null) Breathe(dots, since / Math.Max(0.1, gap), t.TotalSeconds);
        }

        void Build(List<Lyrics.Line> l)
        {
            built = l;
            current = -1;
            reel.Children.Clear(); items.Clear(); starts.Clear(); texts.Clear();
            scroll.BeginAnimation(TranslateTransform.YProperty, null);
            scroll.Y = Slot;
            if (l == null) return;
            Add("", TimeSpan.Zero, l[0].At);
            for (int k = 0; k < l.Count; k++) Add(l[k].Text, l[k].At, k + 1 < l.Count ? l[k + 1].At : l[k].At + TimeSpan.FromSeconds(5));
        }

        void Add(string text, TimeSpan at, TimeSpan next)
        {
            FrameworkElement e;
            if (text.Length > 0)
            {
                var t = new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 17, FontWeight = FontWeights.Bold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 0, 9) };
                t.MouseLeftButtonDown += (s, ev) =>
                {
                    if (ev.ClickCount != 2) return;
                    ev.Handled = true;
                    TimeSpan go = at - Lyrics.Offset;
                    Media.Seek(go < TimeSpan.Zero ? TimeSpan.Zero : go);
                };
                e = t;
            }
            else if ((next - at).TotalSeconds >= 4) e = Dots();
            else e = new Border(); // a short pause: nothing to show
            e.Opacity = 0.22;
            e.RenderTransformOrigin = new Point(0, 0.5);
            e.RenderTransform = new ScaleTransform(0.94, 0.94);
            items.Add(e); starts.Add(at); texts.Add(text);
            reel.Children.Add(e);
        }

        static FrameworkElement Dots()
        {
            var p = new StackPanel { Orientation = Orientation.Horizontal, Height = 22, Margin = new Thickness(2, 0, 0, 9), HorizontalAlignment = HorizontalAlignment.Left };
            for (int k = 0; k < 3; k++)
                p.Children.Add(new Ellipse { Width = 8, Height = 8, Margin = new Thickness(0, 0, 7, 0), Fill = Theme.Primary, Opacity = 0.3, VerticalAlignment = VerticalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(1, 1) });
            return p;
        }

        // Line i becomes the sung one: the column glides so it sits at Slot, and the lines around it change focus
        void Land(int i)
        {
            int was = current;
            current = i;
            if (was >= 0) { var old = items[was] as TextBlock; if (old != null) { old.Text = texts[was]; old.Tag = null; } } // (back to plain text)
            reel.UpdateLayout();
            double y = 0;
            for (int k = 0; k < i; k++) y += items[k].ActualHeight + items[k].Margin.Bottom;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            TimeSpan dur = TimeSpan.FromMilliseconds(was < 0 ? 0 : 560);
            scroll.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(Slot - y, dur) { EasingFunction = ease });
            int lo = Math.Max(0, Math.Min(i, was < 0 ? i : was) - 3), hi = Math.Min(items.Count - 1, Math.Max(i, was) + 5);
            for (int k = lo; k <= hi; k++) Look(items[k], Math.Abs(k - i), dur, ease);
        }

        // d = lines away from the sung one: 0 bright and sharp; further = smaller, dimmer, softer
        static void Look(FrameworkElement e, int d, TimeSpan dur, IEasingFunction ease)
        {
            double op = d == 0 ? 1 : d == 1 ? 0.42 : d == 2 ? 0.3 : 0.22, sc = d == 0 ? 1 : 0.94, blur = d == 0 ? 0 : Math.Min(4, 0.8 + d * 0.9);
            e.BeginAnimation(OpacityProperty, new DoubleAnimation(op, dur) { EasingFunction = ease });
            var st = (ScaleTransform)e.RenderTransform;
            st.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(sc, dur) { EasingFunction = ease });
            st.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(sc, dur) { EasingFunction = ease });
            if (d >= 4) { e.Effect = null; return; } // out of sight: no blur to keep drawing
            var b = e.Effect as BlurEffect;
            if (b == null) { b = new BlurEffect { Radius = blur, RenderingBias = RenderingBias.Performance }; e.Effect = b; }
            b.BeginAnimation(BlurEffect.RadiusProperty, new DoubleAnimation(blur, dur) { EasingFunction = ease });
        }

        // The sung line lights up word by word (frac: how far through the line, 0..1)
        internal static void Words(TextBlock t, string text, double frac)
        {
            if (!"w".Equals(t.Tag))
            {
                t.Inlines.Clear();
                foreach (Match m in Regex.Matches(text, @"\S+\s*")) t.Inlines.Add(new Run(m.Value) { Foreground = Ink(0.4) });
                t.Tag = "w";
            }
            double lit = Math.Max(0, Math.Min(1, frac)) * text.Length, pos = 0;
            foreach (Inline x in t.Inlines)
            {
                var r = (Run)x;
                int len = Math.Max(1, r.Text.Length);
                double a = 0.4 + 0.6 * Math.Max(0, Math.Min(1, (lit - pos) / len));
                pos += len;
                if (!(r.Tag is double) || Math.Abs((double)r.Tag - a) > 0.02) { r.Tag = a; r.Foreground = Ink(a); }
            }
        }

        static Brush Ink(double a)
        {
            Color c = Theme.Primary.Color;
            var b = new SolidColorBrush(Color.FromArgb((byte)(c.A * a), c.R, c.G, c.B));
            b.Freeze();
            return b;
        }

        // Through an instrumental part: the dots fill in one by one as it passes, breathing gently
        static void Breathe(StackPanel dots, double frac, double seconds)
        {
            double pulse = 1 + 0.12 * Math.Sin(seconds * Math.PI); // one breath every 2 s
            for (int k = 0; k < dots.Children.Count; k++)
            {
                var e = (Ellipse)dots.Children[k];
                e.Opacity = 0.3 + 0.7 * Math.Max(0, Math.Min(1, frac * 3 - k));
                var st = (ScaleTransform)e.RenderTransform;
                st.ScaleX = st.ScaleY = pulse;
            }
        }

        void Timing()
        {
            POINT p; Native.GetCursorPos(out p);
            var w = Window.GetWindow(this) as GlassWindow;
            double dpi = w != null ? w.Dpi : App.SystemDpi, off = Lyrics.Offset.TotalSeconds;
            GlassMenu.Show(new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Lyrics are late: show them 0.5 s sooner", () => Lyrics.Nudge(0.5)),
                new GlassMenu.Row("Lyrics are early: show them 0.5 s later", () => Lyrics.Nudge(-0.5)),
                new GlassMenu.Row(off == 0 ? "Timing as published" : "Reset timing (now " + off.ToString("+0.0;-0.0", CultureInfo.InvariantCulture) + " s)", () => Lyrics.Nudge(0)),
            }, new Point(p.X / dpi, p.Y / dpi), false, true);
        }
    }

    // ---------------------------------------------------------------- album colours for the music bars

    // Two colours from the album art (cava / Monstercat style): its most vivid hue and a second one, brightened for
    // the dark bar or deepened for the light one. Grey art gives null: the bars stay plain.
    public static class ArtColors
    {
        static ImageSource forArt;
        static bool forLight, read;
        static Color[] pair;

        public static Color[] Get()
        {
            if (read && Media.Art == forArt && Theme.Light == forLight) return pair;
            read = true; forArt = Media.Art; forLight = Theme.Light; pair = null;
            var b = forArt as BitmapSource;
            if (b != null && b.PixelWidth > 0)
                try { pair = From(b, forLight); } catch (Exception e) { Log.Write("album colours: " + e.Message); }
            return pair;
        }

        public static Color[] From(BitmapSource art, bool light)
        {
            BitmapSource small = new TransformedBitmap(new FormatConvertedBitmap(art, PixelFormats.Bgra32, null, 0), new ScaleTransform(24.0 / art.PixelWidth, 24.0 / art.PixelHeight));
            int w = small.PixelWidth, h = small.PixelHeight;
            var px = new byte[w * h * 4];
            small.CopyPixels(px, w * 4, 0);
            // Colourful pixels by hue (12 slices), weighted by how vivid they are
            var weight = new double[12];
            var sum = new double[12, 3];
            for (int i = 0; i + 3 < px.Length; i += 4)
            {
                double b = px[i] / 255.0, g = px[i + 1] / 255.0, r = px[i + 2] / 255.0, hue, sat, val;
                Hsv(r, g, b, out hue, out sat, out val);
                if (sat < 0.25 || val < 0.2) continue;
                int k = (int)(hue / 30) % 12;
                double wt = sat * val;
                weight[k] += wt; sum[k, 0] += r * wt; sum[k, 1] += g * wt; sum[k, 2] += b * wt;
            }
            int first = Array.IndexOf(weight, weight.Max());
            if (weight[first] < w * h * 0.03) return null; // hardly any colour
            int second = -1;
            for (int k = 0; k < 12; k++)
                if (Math.Min(Math.Abs(k - first), 12 - Math.Abs(k - first)) >= 2 && weight[k] > weight[first] * 0.15 && (second < 0 || weight[k] > weight[second])) second = k;
            double h1 = Hue(sum, weight, first), h2 = second >= 0 ? Hue(sum, weight, second) : h1 + 35;
            return new[] { Tone(h1, light), Tone(h2, light) };
        }

        static double Hue(double[,] sum, double[] wt, int k)
        {
            double h, s, v;
            Hsv(sum[k, 0] / wt[k], sum[k, 1] / wt[k], sum[k, 2] / wt[k], out h, out s, out v);
            return h;
        }

        // Vivid but readable: bright on the black bar, deeper on the light one
        static Color Tone(double hue, bool light) { return FromHsv(hue, light ? 0.75 : 0.55, light ? 0.6 : 1); }

        // A soft wash of the album colours over a widget's glass (strength 0 = none); fades in and out
        public static void Tint(Border sheet, double radius, double strength) { Tint(sheet, radius, strength > 0 ? Get() : null, strength); }

        // The same wash in any two colours (the weather widget's sky)
        public static void Tint(Border sheet, double radius, Color[] c, double strength)
        {
            string key = c == null ? null : c[0] + "|" + c[1] + "|" + strength;
            if (key == sheet.Tag as string) return;
            sheet.Tag = key;
            sheet.CornerRadius = new CornerRadius(radius);
            if (c == null) { GlassWindow.Fade(sheet, 0, 500); return; }
            var g = new LinearGradientBrush(Color.FromArgb((byte)(80 * strength), c[0].R, c[0].G, c[0].B), Color.FromArgb((byte)(45 * strength), c[1].R, c[1].G, c[1].B), new Point(0, 0), new Point(1, 1));
            g.Freeze();
            sheet.Background = g;
            sheet.Opacity = 0;
            GlassWindow.Fade(sheet, 1, 700);
        }

        public static Color Blend(Color a, Color b, double t)
        {
            return Color.FromRgb((byte)(a.R + (b.R - a.R) * t), (byte)(a.G + (b.G - a.G) * t), (byte)(a.B + (b.B - a.B) * t));
        }

        static void Hsv(double r, double g, double b, out double h, out double s, out double v)
        {
            double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b)), d = max - min;
            v = max;
            s = max <= 0 ? 0 : d / max;
            if (d <= 0) { h = 0; return; }
            h = max == r ? 60 * (((g - b) / d) % 6) : max == g ? 60 * ((b - r) / d + 2) : 60 * ((r - g) / d + 4);
            if (h < 0) h += 360;
        }

        static Color FromHsv(double h, double s, double v)
        {
            h = ((h % 360) + 360) % 360;
            double c = v * s, x = c * (1 - Math.Abs(h / 60 % 2 - 1)), m = v - c, r = 0, g = 0, b = 0;
            if (h < 60) { r = c; g = x; } else if (h < 120) { r = x; g = c; } else if (h < 180) { g = c; b = x; }
            else if (h < 240) { g = x; b = c; } else if (h < 300) { r = x; b = c; } else { r = c; b = x; }
            return Color.FromRgb((byte)Math.Round((r + m) * 255), (byte)Math.Round((g + m) * 255), (byte)Math.Round((b + m) * 255));
        }

        // --shot self-check: a red-and-blue picture gives a red and a blue; a grey one gives none
        public static string Check()
        {
            var px = new byte[8 * 8 * 4];
            for (int i = 0; i < 64; i++) { bool red = i < 40; px[i * 4] = (byte)(red ? 30 : 220); px[i * 4 + 1] = 30; px[i * 4 + 2] = (byte)(red ? 220 : 30); px[i * 4 + 3] = 255; }
            var art = BitmapSource.Create(8, 8, 96, 96, PixelFormats.Bgra32, null, px, 32);
            var grey = BitmapSource.Create(8, 8, 96, 96, PixelFormats.Bgra32, null, Enumerable.Repeat((byte)128, 256).ToArray(), 32);
            Color[] c = From(art, false);
            bool ok = c != null && c[0].R > 200 && c[0].B < 150 && c[1].B > 200 && c[1].R < 150 && From(grey, false) == null;
            return (ok ? "PASS" : "FAIL") + " album colour check";
        }
    }

    // Music sleep timer (Now Bar card): pauses whatever plays when it runs out; not kept across a Glass restart
    public static class SleepTimer
    {
        static DateTime? until;
        static System.Windows.Threading.DispatcherTimer tick;
        static readonly int[] Steps = { 15, 30, 60 };

        public static void Next()
        {
            int left = until == null ? 0 : (int)Math.Ceiling((until.Value - DateTime.UtcNow).TotalMinutes);
            int next = Steps.FirstOrDefault(m => m > left + 1); // the next step up, or off after 60
            until = next > 0 ? DateTime.UtcNow.AddMinutes(next) : (DateTime?)null;
            if (tick == null)
            {
                tick = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(15) };
                tick.Tick += (s, e) =>
                {
                    if (until == null) { tick.Stop(); return; }
                    if (DateTime.UtcNow < until.Value) return;
                    until = null; tick.Stop();
                    Media.Pause(); // (pause, not toggle: a stale Playing flag would start the music; Play picks up where it was)
                };
            }
            if (until != null) tick.Start(); else tick.Stop();
        }

        public static string Label()
        {
            if (until == null) return "\u263E  Sleep timer";
            int m = Math.Max(1, (int)Math.Ceiling((until.Value - DateTime.UtcNow).TotalMinutes));
            return "\u263E  Stops in " + m + " min";
        }
    }
}
