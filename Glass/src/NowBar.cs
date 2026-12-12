// Now Bar (Samsung One UI 8 style, inside the menu bar; no fake notch): a small capsule showing what's going on:
// music (idle: a tiny pill, the album art and 4 bars in its colours; a new song grows it for 3 s with the title and
// artist; a click grows it into the player; scrolling on it turns the volume), a timer (countdown), charging (bolt, progress to the limit), the file shelf,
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
        // Capsule = what the menu bar places: the main pill (with the pancake layers of a stack under it) and, when two or
        // more activities run, a small round pill for the second one beside it (the iPhone's split island)
        public readonly Border Capsule = new Border { Margin = new Thickness(3, 0, 5, 0), VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Hand, Visibility = Visibility.Collapsed, Background = Brushes.Transparent };
        readonly Border pill = new Border { Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Padding = new Thickness(5, 0, 11, 0), VerticalAlignment = VerticalAlignment.Top, ClipToBounds = true, RenderTransformOrigin = new Point(0.5, 0.5) };
        readonly Grid stack = new Grid { VerticalAlignment = VerticalAlignment.Center }; // the pill on top of its layers
        readonly Border[] layers = new Border[2];
        readonly Border mini = new Border { Width = PillH, Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Margin = new Thickness(5, 0, 0, 0), VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed, RenderTransformOrigin = new Point(0.5, 0.5), Opacity = 0 };
        readonly Grid miniFace = new Grid();
        readonly Ring miniRing = new Ring { Width = PillH - 4, Height = PillH - 4 };
        readonly TextBlock miniGlyph = new TextBlock { FontFamily = Dropdown.Icons, FontSize = 10.5, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        readonly Border miniArt = new Border { Width = PillH - 4, Height = PillH - 4, CornerRadius = new CornerRadius((PillH - 4) / 2), Visibility = Visibility.Collapsed };
        readonly StackPanel row = new StackPanel { Orientation = Orientation.Horizontal, RenderTransform = new TranslateTransform() };
        readonly TextBlock icon = new TextBlock { FontFamily = Dropdown.Icons, FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
        readonly Grid iconBox = new Grid { VerticalAlignment = VerticalAlignment.Center }; // the icon, and a download's progress ring around it
        readonly Ellipse dlRing = new Ellipse { Width = 17, Height = 17, StrokeThickness = 1.6, Visibility = Visibility.Collapsed, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(-90), IsHitTestVisible = false };
        string dlDone; // the download whose tick has popped
        readonly TextBlock text = new TextBlock { FontFamily = Theme.Text, FontSize = 12, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 1), TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 230 };
        readonly Bars bars = new Bars(4) { Width = 16, Height = 12, Margin = new Thickness(7, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly Border cover = new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(4.5), VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed }; // the song's album art
        readonly Border progress = new Border { Height = 2, CornerRadius = new CornerRadius(1), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 2) };
        readonly SolidColorBrush fill = new SolidColorBrush(), miniFill = new SolidColorBrush(), layerFill = new SolidColorBrush(); // own brushes: a moment can tint them
        readonly ScaleTransform pillScale = new ScaleTransform(1, 1), miniScale = new ScaleTransform(1, 1);
        readonly TranslateTransform miniMove = new TranslateTransform(); // (iPhone style: the small pill pinches off the big one's side)
        // iPhone style: volume, brightness and the mic show in the island itself (the pill grows into a level)
        const double AlertW = 96;
        readonly Grid alertTrack = new Grid { Width = AlertW, Height = 5, Margin = new Thickness(8, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
        readonly Border alertFill = new Border { CornerRadius = new CornerRadius(2.5), HorizontalAlignment = HorizontalAlignment.Left, Width = AlertW };
        readonly TranslateTransform alertMove = new TranslateTransform { X = -AlertW };
        string alertGlyph, alertText; double alertLevel; bool alertRed; DateTime alertUntil;
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) }, settle = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2.5) };
        readonly DispatcherTimer hoverWait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(420) }, gestureEnd = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(260) };
        const double PillH = 24;
        readonly List<string> order = new List<string>(); // what shows: the front one first, then the rest by rank
        readonly Dictionary<string, DateTime> since = new Dictionary<string, DateTime>(); // when each came on (or last had news)
        string pinned, moment; DateTime momentUntil; // a swipe's choice; a short "look at this" that covers it
        public static readonly List<string> Shelf = new List<string>();
        static readonly Dictionary<string, DateTime> shelvedAt = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase); // files leave the shelf after a day
        internal string btName; internal int btLevel; DateTime btUntil; // the device that just connected (shown for 6 s)
        internal string rainText; DateTime rainUntil; // rain on its way (the weather widget; shown for 8 s)
        string calShown; // the meeting (and whether it started) last brought to the front
        bool peeking, dropHint, wasPlaying, wasCall, wasLowBattery, wasEarbudsLow, wasStopwatch, pulsing;
        string lastTrack, shownFront, shownMini, hoverKind;
        readonly SolidColorBrush frontTint = new SolidColorBrush(Colors.White), miniTint = new SolidColorBrush(Colors.White); // the activity's colour (glides when it changes)
        Color frontTo, miniTo;
        ImageSource lastArt;
        bool wasCharging;
        int shownLayers = -1;
        HashSet<string> dlSeen = new HashSet<string>();
        NowCard card;
        public static NowBar Current;

        // Pills of their own beside the Now Bar (the assistant's), placed by the menu bar next to the capsule; in the islands
        // look each visible one is an island too. Shown whether or not the capsule has anything.
        public readonly StackPanel Side = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };

        static readonly string[] Kinds = { "call", "music", "scores", "timer", "stopwatch", "game", "calendar", "charging", "battery", "earbuds", "bluetooth", "rain", "shelf", "download", "copy", "vpn", "hotspot" };

        public NowBar()
        {
            Current = this;
            icon.Foreground = frontTint; text.Foreground = Theme.Primary; progress.Background = frontTint;
            icon.Margin = new Thickness(4, 0, 0, 0);
            alertTrack.Children.Add(new Border { CornerRadius = new CornerRadius(2.5), Background = Theme.Faint });
            alertTrack.Children.Add(alertFill);
            alertFill.RenderTransform = alertMove;
            alertTrack.Clip = new RectangleGeometry(new Rect(0, 0, AlertW, 5), 2.5, 2.5);
            alertFill.Background = frontTint;
            iconBox.Children.Add(dlRing); iconBox.Children.Add(icon);
            iconBox.Margin = icon.Margin; icon.Margin = new Thickness(0);
            icon.HorizontalAlignment = HorizontalAlignment.Center;
            // a download (Settings > Animations "Downloads"): the arrow bobs while it runs
            Motion.Live("download", () => shownFront == "download" && Downloads.List.Count > 0 && !Downloads.List[0].Finished && pill.IsVisible && Motion.Style("download") == 0, Motion.Bob(icon, "download", 4, 700));
            row.Children.Add(cover); row.Children.Add(iconBox); row.Children.Add(alertTrack); row.Children.Add(text); row.Children.Add(bars);
            var g = new Grid();
            g.Children.Add(row);
            g.Children.Add(progress);
            pill.Child = g;
            pill.Background = fill;
            pill.RenderTransform = pillScale;
            // The pancake: up to two narrower plates peek out under the pill when more is running than the two pills show.
            // Each is cut to the 1.5 px sliver below the one above it: the pill is see-through, and whole plates showed
            // through it as a muddy second shape.
            for (int i = 0; i < 2; i++)
            {
                layers[i] = new Border { Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Background = layerFill, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(7 * (i + 1), 1.5 * (i + 1), 7 * (i + 1), 0), Opacity = 0,
                    Clip = new RectangleGeometry(new Rect(0, PillH - 1.5, 10000, 1.5)) };
                stack.Children.Insert(0, layers[i]);
            }
            stack.Children.Add(pill);
            stack.Height = PillH + 3; // (two 1.5 px slivers: fits the 30 px bar with the pill centred on the islands)
            miniFace.Children.Add(miniRing); miniFace.Children.Add(miniGlyph); miniFace.Children.Add(miniArt);
            mini.Child = miniFace;
            mini.Background = miniFill;
            var mt = new TransformGroup(); mt.Children.Add(miniScale); mt.Children.Add(miniMove);
            mini.RenderTransform = mt;
            Panel.SetZIndex(stack, 1); // (the small pill comes out from under the big one)
            miniGlyph.Foreground = miniTint; miniRing.Stroke = miniTint;
            var both = new StackPanel { Orientation = Orientation.Horizontal };
            both.Children.Add(stack); both.Children.Add(mini);
            Capsule.Child = both;
            Restyle();
            pill.MouseLeftButtonUp += (s, e) => { PressPill(false); e.Handled = true; if (DateTime.UtcNow >= alertUntil) Open(order.Count > 0 ? order[0] : null, false); }; // (an alert has no card)
            pill.MouseLeftButtonDown += (s, e) => PressPill(true);
            pill.MouseLeave += (s, e) => PressPill(false);
            mini.MouseLeftButtonUp += (s, e) => { e.Handled = true; if (order.Count > 1) Pick(order[1]); };
            Capsule.MouseWheel += (s, e) => { e.Handled = true; if (order.Count > 0 && order[0] == "music" && !mini.IsMouseOver) WheelVolume(e.Delta); else Wheel(e.Delta); };
            // Rest the mouse on a pill and its card opens (a click keeps it open); moving away closes it
            pill.MouseEnter += (s, e) => { hoverKind = "front"; hoverWait.Stop(); hoverWait.Start(); };
            mini.MouseEnter += (s, e) => { hoverKind = "mini"; hoverWait.Stop(); hoverWait.Start(); };
            pill.MouseLeave += (s, e) => hoverWait.Stop();
            mini.MouseLeave += (s, e) => hoverWait.Stop();
            hoverWait.Tick += (s, e) =>
            {
                hoverWait.Stop();
                if (card != null || dropHint || order.Count == 0 || DateTime.UtcNow < alertUntil) return;
                if (hoverKind == "mini" && mini.IsMouseOver && order.Count > 1) Open(order[1], true);
                else if (hoverKind == "front" && pill.IsMouseOver) Open(order[0], true);
            };
            gestureEnd.Tick += (s, e) => { gestureEnd.Stop(); wheelSum = 0; wheelUsed = false; wheelVolume = -1; };
            tick.Tick += (s, e) => Update();
            settle.Tick += (s, e) => { settle.Stop(); peeking = false; Update(); };
            Media.Changed += () =>
            {
                string track = Media.Has ? Media.Title + "|" + Media.Artist : null;
                // a new song, or playing again (Spotify picks up the song it was on): music comes forward
                if (Media.Playing && (track != null && track != lastTrack || !wasPlaying)) Event("music");
                lastTrack = track;
                wasPlaying = Media.Playing;
                Update();
                // a new cover while the song is in front: the pill glows in the cover's colour for a moment
                if (Media.Playing && Media.Art != null && Media.Art != lastArt && order.Count > 0 && order[0] == "music")
                {
                    Color[] ac = ArtColors.Get();
                    if (ac != null) { Color f = PillColor(); Moment(Color.FromArgb(f.A, (byte)((ac[0].R + f.R) / 2), (byte)((ac[0].G + f.G) / 2), (byte)((ac[0].B + f.B) / 2))); }
                }
                lastArt = Media.Art;
            };
            Countdown.Changed += () => { if (Countdown.Running && !since.ContainsKey("timer")) Event("timer"); else Update(); };
            Downloads.Changed += () =>
            {
                // A new download, or one that just finished: it comes up briefly ("Done" in green), then goes back under the music
                var now = new HashSet<string>(Downloads.List.Select(d => d.Key + d.Finished));
                bool done = Downloads.List.Any(d => d.Finished && !dlSeen.Contains(d.Key + d.Finished));
                bool fresh = now.Any(k => !dlSeen.Contains(k));
                dlSeen = now;
                if (fresh) { if (Event("download") && done) Moment(Green); } else Update();
            };
            Downloads.Start();
            Calls.Changed += () => { if (Calls.Active && !wasCall) { if (Event("call")) Moment(Green); } wasCall = Calls.Active; Update(); };
            Copies.Changed += () => { if (Copies.Active && !since.ContainsKey("copy")) Event("copy"); else Update(); };
            NetStatus.Changed += Update;
            Earbuds.Changed += () => { if (Earbuds.Low && !wasEarbudsLow) { if (Event("earbuds")) Moment(Amber); } wasEarbudsLow = Earbuds.Low; Update(); };
            LapWatch.Changed += () => { if (LapWatch.Running && !wasStopwatch) Event("stopwatch"); wasStopwatch = LapWatch.Running; Update(); };
            Scores.Changed += () => { if (Scores.LastEvent != null) { if (Event("scores")) Moment(Blue); } else Update(); };
            GameSession.Changed += () => { if (!GameSession.Active && DateTime.UtcNow < GameSession.LastUntil) Event("game"); else Update(); };
            Calls.Start(); Copies.Start(); NetStatus.Start(); Earbuds.Start(); Scores.Start(); GameSession.Start();
            Update();
            tick.Start();
        }

        static readonly Color Green = Color.FromRgb(48, 209, 88), Amber = Color.FromRgb(255, 159, 10), Red = Color.FromRgb(255, 69, 58), Blue = Color.FromRgb(10, 132, 255);

        // The pills follow light / dark mode (each Update; a moment's colour wash runs on top and ends by itself)
        // Each pill keeps a soft wash of its activity's colour (the cover, the call app, the timer's orange...), not
        // plain black: it glides along when the activity or the song changes
        Color fillTo, miniFillTo;
        void Restyle()
        {
            Color c = PillColor();
            Glide(fill, ref fillTo, Washed(c, frontTo));
            Glide(miniFill, ref miniFillTo, Washed(c, miniTo));
            Color g = Theme.FillHover.Color; // (the plates: grey, so they read under a black island pill too)
            layerFill.Color = Islands ? g : Color.FromArgb((byte)(c.A * 0.8), c.R, c.G, c.B);
        }

        static Color Washed(Color pill, Color tint)
        {
            if (tint.A == 0) return pill;
            double k = Theme.Light ? 0.14 : 0.24;
            return Color.FromArgb(pill.A, (byte)(pill.R + (tint.R - pill.R) * k), (byte)(pill.G + (tint.G - pill.G) * k), (byte)(pill.B + (tint.B - pill.B) * k));
        }

        // Islands look (MenuBar): the pills ARE the bar's black islands, each cut to its own shape, like the iPhone's;
        // on the plain bar they're grey on black
        public bool Islands;
        Color PillColor() { return Islands ? Theme.Bar.Color : Theme.FillHover.Color; }

        // What the islands window is cut to: the pill, the small pill and the plates showing (the plates' full shapes:
        // the pill covers all but their slivers)
        public List<FrameworkElement> IslandParts()
        {
            var parts = new List<FrameworkElement>();
            if (Side.Visibility == Visibility.Visible) foreach (FrameworkElement e in Side.Children) if (e.Visibility == Visibility.Visible) parts.Add(e);
            if (Capsule.Visibility != Visibility.Visible) return parts;
            parts.Add(pill);
            if (mini.Visibility == Visibility.Visible) parts.Add(mini);
            for (int i = 0; i < Math.Max(0, shownLayers); i++) parts.Add(layers[i]);
            return parts;
        }

        // ---------------------------------------------------------- which activities are on, and in what order

        // Live activity types switched off in Settings > Menu Bar (live_<group>) never show
        public static string LiveGroup(string kind)
        {
            switch (kind)
            {
                case "stopwatch": return "timer";
                case "copy": return "download";
                case "battery": return "charging";
                case "bluetooth": return "earbuds";
                case "hotspot": return "vpn";
                default: return kind;
            }
        }

        bool Active(string kind)
        {
            if (kind != "shelf" && !Settings.On("live_" + LiveGroup(kind), true)) return false;
            switch (kind)
            {
                case "music": return Media.Has;
                case "timer": return Countdown.Running;
                case "charging": return Charging() != null;
                case "shelf":
                    if (Shelf.Count > 0) Shelf.RemoveAll(f => { DateTime t; return shelvedAt.TryGetValue(f, out t) && DateTime.UtcNow - t > TimeSpan.FromDays(1); });
                    if (shelvedAt.Count > Shelf.Count) foreach (string f in shelvedAt.Keys.ToList()) if (!Shelf.Contains(f, StringComparer.OrdinalIgnoreCase)) shelvedAt.Remove(f); // (files that left the shelf)
                    return Shelf.Count > 0;
                case "calendar": return Calendar.Next != null;
                case "bluetooth": return DateTime.UtcNow < btUntil;
                case "rain": return DateTime.UtcNow < rainUntil;
                case "download": return Downloads.List.Count > 0;
                case "call": return Calls.Active;
                case "copy": return Copies.Active;
                case "stopwatch": return LapWatch.Running;
                case "scores": return Scores.Active;
                case "game": return GameSession.Active || DateTime.UtcNow < GameSession.LastUntil;
                case "earbuds": return Earbuds.Connected && Earbuds.Level >= 0;
                case "battery": return LowBattery() != null;
                case "vpn": return NetStatus.Vpn != null;
                case "hotspot": return NetStatus.Hotspot;
            }
            return false;
        }

        // Live things on top (a call, music playing, a match), long jobs and steady states at the bottom: a 15 h
        // download never pushes the song away; it only comes up for a moment when it starts or finishes
        int Tier(string kind)
        {
            switch (kind)
            {
                case "call": return 0;
                case "music": return Media.Playing ? 1 : 3;
                case "scores": return Scores.Live ? 1 : 3;
                case "timer": case "stopwatch": case "calendar": case "game": case "battery": return 2;
                case "download": case "copy": return 4;
                case "earbuds": case "vpn": case "hotspot": return 5;
            }
            return 3;
        }

        // Battery low on battery power: (percent, time left or null)
        static Tuple<int, TimeSpan?> LowBattery()
        {
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            if (ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online || ps.BatteryLifePercent > 0.2f || ps.BatteryLifePercent <= 0) return null;
            int secs = ps.BatteryLifeRemaining;
            return Tuple.Create((int)Math.Round(ps.BatteryLifePercent * 100), secs > 0 ? (TimeSpan?)TimeSpan.FromSeconds(secs) : null);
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

        // Something happened: that activity comes to the front for a few seconds (the pill widens), then the order is
        // back to how it was. False (nothing shown) when that activity is switched off in Settings: no colour wash then
        public bool Event(string kind)
        {
            if (kind != "shelf" && !Settings.On("live_" + LiveGroup(kind), true)) { Update(); return false; }
            since[kind] = DateTime.UtcNow;
            moment = kind;
            momentUntil = DateTime.UtcNow.AddSeconds(4);
            peeking = true;
            settle.Interval = TimeSpan.FromSeconds(kind == "music" ? 3 : 2.5); // (a new song: 3 s of title and artist)
            settle.Stop(); settle.Start();
            Update();
            return true;
        }

        // A colour wash over the pill and a small bounce: done (green), needs you (amber), a goal (accent)
        void Moment(Color c)
        {
            var back = new ColorAnimation(c, fillTo, Motion.T("island", 1800)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } }; // (afterwards the pill's own colour again)
            back.Completed += (s, e) => { fill.BeginAnimation(SolidColorBrush.ColorProperty, null); fill.Color = fillTo; };
            fill.BeginAnimation(SolidColorBrush.ColorProperty, back);
            if (!pulsing) Bounce(pillScale, 1.07); // (the timer's breathing keeps the scale)
        }

        void Bounce(ScaleTransform s, double to)
        {
            var a = new DoubleAnimation(to, 1, Motion.T("island", 520)) { EasingFunction = new Spring() };
            s.BeginAnimation(ScaleTransform.ScaleXProperty, a);
            s.BeginAnimation(ScaleTransform.ScaleYProperty, a);
            Moving(540);
        }

        // Islands look: the window is cut to the pills' shapes, so while they bounce or slide it's re-cut each frame
        void Moving(int ms) { if (Islands && MenuBar.Current != null) MenuBar.Current.Reshape(ms); }

        // iPhone style: the pill sinks a little under a press
        bool pillDown;
        void PressPill(bool down)
        {
            if (down == pillDown || pulsing || (down && !Theme.IPhone)) return;
            pillDown = down;
            if (down)
            {
                var a = new DoubleAnimation(0.94, Motion.T("island", 90)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
                pillScale.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                pillScale.BeginAnimation(ScaleTransform.ScaleYProperty, a);
                Moving(120);
            }
            else Bounce(pillScale, pillScale.ScaleX);
        }

        // A banner dropping out of the island (iPhone style): the pill gives a small kick
        public bool CardOpen { get { return card != null; } }
        public void Nudge() { if (Capsule.Visibility == Visibility.Visible && !pulsing && !hiding) Bounce(pillScale, 1.06); }

        // A system alert in the island (Hud.cs, iPhone style): glyph, label, level 0..1 (-1: none), red = the mic went
        // off. False when the island isn't on screen (bar off or hidden, full screen, the card open): Hud shows its box.
        public bool Alert(string glyph, string label, double level, bool red)
        {
            MenuBar mb = MenuBar.Current;
            if (mb == null || mb.Off || !mb.IsVisible || card != null || dropHint || Glass.Focus.Fullscreen() || Native.FullscreenInFront()) return false; // (the second: Launchpad / Mission Control cover the bar)
            bool fresh = DateTime.UtcNow >= alertUntil && Capsule.Visibility == Visibility.Visible && !hiding; // (a hidden island grows in instead)
            alertGlyph = glyph; alertText = label; alertLevel = level; alertRed = red;
            alertUntil = DateTime.UtcNow.AddSeconds(1.6);
            Update();
            if (fresh && !pulsing) Bounce(pillScale, 1.05);
            return true;
        }

        // Trackpads send a stream of small scroll steps (and keep sending after the fingers lift): one swipe = one
        // switch. A gesture ends after 260 ms without steps; a mouse wheel's notch is a gesture of its own.
        int wheelSum; bool wheelUsed;
        void Wheel(int delta)
        {
            gestureEnd.Stop(); gestureEnd.Start();
            if (wheelUsed) return;
            wheelSum += delta;
            if (Math.Abs(wheelSum) < 40) return;
            wheelUsed = true;
            Switch(wheelSum < 0 ? 1 : -1);
        }

        public void CapsuleWheel(int delta) { Wheel(delta); }

        // Music in front: scrolling on the pill turns the volume, 2% a notch (a touchpad's small steps in proportion).
        // The level is kept here through a gesture (the notice of the last step may not be back yet); the HUD shows it
        double wheelVolume = -1;
        void WheelVolume(int delta)
        {
            gestureEnd.Stop(); gestureEnd.Start();
            double v = wheelVolume >= 0 ? wheelVolume : Volume.Notified;
            wheelVolume = Math.Max(0, Math.Min(1, v + delta / 120.0 * 0.02));
            Volume.SetSoon(wheelVolume);
        }

        // Through the stack in rank order, wrapping around; the one you land on stays in front
        void Switch(int step)
        {
            List<string> ranked = Ranked();
            if (ranked.Count < 2) return;
            int at = order.Count > 0 ? ranked.IndexOf(order[0]) : 0;
            Pick(ranked[((at < 0 ? 0 : at) + step + ranked.Count) % ranked.Count], step);
        }

        void Pick(string kind, int step = 1)
        {
            pinned = kind;
            moment = null;
            slide = step;
            Update();
            if (card != null && order.Count > 0) card.Show(order[0]);
        }

        int slide; // the next front change slides in from below (1) or above (-1)

        List<string> Ranked()
        {
            return Kinds.Where(k => since.ContainsKey(k)).OrderBy(k => Tier(k)).ThenByDescending(k => since[k]).ToList();
        }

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
            // A meeting comes to the front 10 minutes before it starts, and again when it starts (with a glow)
            Restyle();
            Calendar.Event meeting = Calendar.Next;
            string ck = meeting != null ? meeting.Uid + meeting.Start.Ticks + (meeting.Start <= DateTime.Now ? "+" : "") : null;
            if (ck != calShown) { calShown = ck; if (ck != null) { if (Event("calendar")) Moment(Blue); return; } }
            DateTime now = DateTime.UtcNow;
            foreach (string k in Kinds)
            {
                bool on = Active(k);
                if (on && !since.ContainsKey(k)) { since[k] = now; if (k == "charging" && !wasCharging) { wasCharging = true; Event(k); return; } }
                if (!on && since.Remove(k)) { if (k == "charging") wasCharging = false; if (pinned == k) pinned = null; }
            }
            var low = LowBattery();
            bool veryLow = low != null && low.Item1 <= 10;
            bool lowNews = veryLow && !wasLowBattery;
            wasLowBattery = veryLow; // (before Event: Event runs Update again, which recursed until the stack overflowed)
            if (lowNews) { if (Event("battery")) Moment(Red); return; }
            if (dropHint) { ShowFront("drop", "", "Drop to keep on the shelf", -1, false); ShowRest(new List<string>()); return; }
            if (now < alertUntil) { ShowFront("alert", alertGlyph, alertText, -1, false); ShowRest(new List<string>()); return; }
            List<string> ranked = Ranked();
            if (ranked.Count == 0)
            {
                order.Clear();
                // Nothing on: Settings' bar_idle says what the island shows (hide | date | weather; weather hides until a report is in)
                string idle = Settings.Get("bar_idle", "hide");
                Weather.Report w = Weather.Last;
                if (idle == "date") ShowFront("idle", "\uE787", DateTime.Now.ToString("ddd d MMM", System.Globalization.CultureInfo.CurrentCulture), -1, false);
                else if (idle == "weather" && w != null) ShowFront("idle", Weather.Symbol(w.Code), w.Temp + "\u00B0  " + Weather.Describe(w.Code), -1, false);
                else { Hide(); return; }
                ShowRest(new List<string>());
                return;
            }
            // The front: a moment (a few seconds), a timer in its last 10 s, your swipe, else the top of the rank
            bool timerEnding = Countdown.Running && !Countdown.Paused && Countdown.Left.TotalSeconds <= 10;
            string front = moment != null && now < momentUntil && since.ContainsKey(moment) ? moment
                : timerEnding ? "timer"
                : pinned != null && since.ContainsKey(pinned) ? pinned
                : ranked[0];
            if (moment != null && now >= momentUntil) moment = null;
            order.Clear();
            order.Add(front);
            order.AddRange(ranked.Where(k => k != front));
            Pulse(front == "timer" && timerEnding);
            switch (front)
            {
                case "music":
                    double frac = Media.Duration.TotalSeconds > 0 ? Media.Position.TotalSeconds / Media.Duration.TotalSeconds : -1;
                    ShowFront(front, Media.Playing ? "" : "", peeking ? Media.Title + (Media.Artist != null ? "  " + Media.Artist : "") : "", frac, true, peeking ? Media.Title : null); // (idle: just the art and the bars, which lie flat while paused)
                    break;
                case "timer":
                    ShowFront(front, "", (Countdown.Paused ? "Paused  " : "") + Countdown.Text(Countdown.Left), 1 - Countdown.Left.TotalSeconds / Math.Max(1, Countdown.Total.TotalSeconds), false);
                    break;
                case "charging":
                    var c = Charging();
                    if (c == null) break;
                    string t = c.Item3 != null ? Charge.Short(c.Item3.Value) + " to " + c.Item2 + "%" : c.Item1 + "%";
                    ShowFront(front, "", peeking ? t : c.Item1 + "%", Math.Min(1, c.Item1 / (double)c.Item2), false);
                    break;
                case "shelf":
                    ShowFront(front, "", Shelf.Count + (Shelf.Count == 1 ? " file" : " files"), -1, false);
                    break;
                case "calendar":
                    if (meeting == null) break;
                    ShowFront(front, "", (peeking ? meeting.Title : Short(meeting.Title, 16)) + "  ·  " + Calendar.When(meeting), -1, false);
                    break;
                case "bluetooth":
                    ShowFront(front, btName == "Controller" ? "" : "", btName + (btLevel >= 0 ? "  ·  " + btLevel + "%" : ""), -1, false);
                    break;
                case "rain":
                    ShowFront(front, "☔", rainText, -1, false);
                    break;
                case "download": // the biggest (or the one just done), "+2" for the others
                    Downloads.Item d = Downloads.List[0];
                    string more = Downloads.List.Count > 1 ? "  +" + (Downloads.List.Count - 1) : "";
                    // the picked look: a ring fills round the arrow (2nd: the line under it), then a green tick pops in
                    bool rich = Motion.Rich("download"), ringed = rich && Motion.Style("download") == 0;
                    if (d.Finished) ShowFront(front, rich ? "\uE73E" : "", "Done  ·  " + (peeking ? d.Name : Short(d.Name, 18)) + more, -1, false);
                    else ShowFront(front, "", (peeking ? d.Name : Short(d.Name, 18)) + "  ·  " + (d.Frac >= 0 ? (int)(d.Frac * 100) + "%" : d.Done > 0 ? Downloads.Size(d.Done) : d.Source) + more, ringed ? -1 : d.Frac, false);
                    Ring(ringed && !d.Finished ? d.Frac : -1);
                    if (d.Finished && rich)
                    {
                        icon.Foreground = new SolidColorBrush(Green);
                        if (dlDone != d.Key) { dlDone = d.Key; Motion.Pop(icon, "download", 0.3, 350); }
                    }
                    Motion.Recheck();
                    break;
                case "call":
                    ShowFront(front, Calls.MicMuted ? "" : "", (peeking ? Calls.App + "  ·  " : Short(Calls.App, 14) + "  ·  ") + Countdown.Text(now - Calls.Since), -1, false);
                    break;
                case "copy":
                    ShowFront(front, "", (Copies.Count > 1 ? "Copying " + Copies.Count + " jobs" : "Copying") + (Copies.Percent >= 0 ? "  ·  " + Copies.Percent + "%" : ""), Copies.Percent / 100.0, false);
                    break;
                case "stopwatch":
                    ShowFront(front, "", (LapWatch.Paused ? "Paused  " : "") + Countdown.Text(LapWatch.Elapsed), -1, false);
                    break;
                case "scores":
                    ShowFront(front, "⚽", Scores.Home + "  " + Scores.HomeScore + " – " + Scores.AwayScore + "  " + Scores.Away + "  ·  " + Scores.Clock, -1, false);
                    break;
                case "game":
                    if (GameSession.Active) ShowFront(front, "", (peeking ? GameSession.Name : Short(GameSession.Name, 16)) + "  ·  " + Countdown.Text(now - GameSession.Since) + (GameSession.Mode != null ? "  ·  " + GameSession.Mode : ""), -1, false);
                    else ShowFront(front, "", "Played " + Charge.Short(GameSession.LastPlayed) + "  ·  " + Short(GameSession.LastName, 16), -1, false);
                    break;
                case "earbuds":
                    ShowFront(front, "", Short(Earbuds.Name, 16) + "  ·  " + Earbuds.Level + "%", Earbuds.Level / 100.0, false);
                    break;
                case "battery":
                    ShowFront(front, "", low.Item1 + "%" + (low.Item2 != null ? "  ·  " + Charge.Short(low.Item2.Value) + " left" : ""), low.Item1 / 100.0, false);
                    break;
                case "vpn":
                    ShowFront(front, "", peeking ? "VPN  ·  " + NetStatus.Vpn : "VPN", -1, false);
                    break;
                case "hotspot":
                    ShowFront(front, "", "Hotspot" + (NetStatus.HotspotClients > 0 ? "  ·  " + NetStatus.HotspotClients + (NetStatus.HotspotClients == 1 ? " device" : " devices") : ""), -1, false);
                    break;
            }
            ShowRest(order);
        }

        static string Short(string s, int n) { return s == null ? "" : s.Length > n ? s.Substring(0, n - 1) + "…" : s; }

        ImageSource shownCover;
        static readonly FontFamily Symbols = new FontFamily("Segoe UI Symbol");

        // A download's progress ring round the icon (frac < 0: none). Drawn as a dashed circle: dash = the done part
        void Ring(double frac)
        {
            dlRing.Visibility = frac >= 0 ? Visibility.Visible : Visibility.Collapsed;
            if (frac < 0) return;
            dlRing.Stroke = frontTint;
            double turn = Math.PI * (dlRing.Width - dlRing.StrokeThickness) / dlRing.StrokeThickness; // (dashes count in stroke widths)
            dlRing.StrokeDashArray = new DoubleCollection { Math.Max(0.01, turn * Math.Min(1, frac)), turn * 2 };
        }

        // bold: the label's first part in bold, the rest dimmer (a new song's title, then its artist)
        void ShowFront(string kind, string glyph, string label, double frac, bool music, string bold = null)
        {
            icon.Foreground = frontTint; // (a finished download's tick is green)
            if (kind != "download") Ring(-1);
            bool changed = kind != shownFront;
            if (changed && shownFront != null) SlideIn();
            shownFront = kind;
            icon.Text = glyph;
            icon.FontFamily = glyph.Length > 0 && glyph[0] < '' ? Symbols : Dropdown.Icons; // the icon fonts have no umbrella or ball
            Glide(frontTint, ref frontTo, TintColor(kind));
            Restyle();
            // Music: the album art instead of an icon (when the app gives one)
            bool art = music && Media.Art != null;
            if (art && shownCover != Media.Art) { shownCover = Media.Art; cover.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill }; }
            cover.Visibility = art ? Visibility.Visible : Visibility.Collapsed;
            iconBox.Visibility = art ? Visibility.Collapsed : Visibility.Visible;
            Visibility track = kind == "alert" && alertLevel >= 0 ? Visibility.Visible : Visibility.Collapsed;
            if (track == Visibility.Visible)
            {
                double w = AlertW * Math.Max(0, Math.Min(1, alertLevel));
                double was = alertMove.X; // (the level: the full-width fill slid left in the rounded track, a transform)
                alertMove.BeginAnimation(TranslateTransform.XProperty, null);
                alertMove.X = w - AlertW;
                if (alertTrack.Visibility == Visibility.Visible) alertMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(was, w - AlertW, Motion.T("island", 120)) { FillBehavior = FillBehavior.Stop });
            }
            if (text.Text != label || alertTrack.Visibility != track) GrowTo(() => { Label(label, bold); alertTrack.Visibility = track; });
            bars.Visibility = music ? Visibility.Visible : Visibility.Collapsed;
            bool line = frac >= 0.02 && !music; // (a line just begun was a stray dot)
            progress.Visibility = line ? Visibility.Visible : Visibility.Collapsed;
            if (line) progress.Width = Math.Max(2, (pill.ActualWidth - 16) * Math.Max(0, Math.Min(1, frac)));
            if (Capsule.Visibility != Visibility.Visible || hiding)
            {
                if (Capsule.Visibility != Visibility.Visible) { Capsule.Visibility = Visibility.Visible; Capsule.BeginAnimation(UIElement.OpacityProperty, null); Capsule.Opacity = 0; }
                bool back = hiding;
                hiding = false;
                GlassWindow.Fade(Capsule, 1, 260); // (from where a fade-out got to)
                Bounce(pillScale, back ? pillScale.ScaleX : 0.86); // (grows in from a little smaller, like the island)
            }
        }

        void Label(string label, string bold)
        {
            if (bold == null || !label.StartsWith(bold, StringComparison.Ordinal)) text.Text = label;
            else
            {
                text.Inlines.Clear();
                text.Inlines.Add(new Run(bold) { FontWeight = FontWeights.Bold });
                text.Inlines.Add(new Run(label.Substring(bold.Length)) { Foreground = Theme.Secondary });
            }
            text.Visibility = label.Length > 0 ? Visibility.Visible : Visibility.Collapsed; // (idle music: no gap for an empty label)
        }

        // The new front rises into the pill (or drops in, swiping back) while it fades in: a deck being flipped
        void SlideIn()
        {
            var move = (TranslateTransform)row.RenderTransform;
            double from = slide < 0 ? -10 : 10;
            slide = 1;
            move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(from, 0, Motion.T("island", 420)) { EasingFunction = new Spring() });
            row.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, Motion.T("island", 260)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }

        // The second activity in the small round pill, the rest as pancake layers under the main one
        void ShowRest(List<string> list)
        {
            string second = list.Count > 1 ? list[1] : null;
            if (second != shownMini)
            {
                bool was = shownMini != null;
                shownMini = second;
                if (second == null)
                {
                    var away = new DoubleAnimation(0, Motion.T("island", 180));
                    away.Completed += (s, e) => { if (shownMini == null) { mini.Visibility = Visibility.Collapsed; miniMove.BeginAnimation(TranslateTransform.XProperty, null); miniMove.X = 0; } };
                    mini.BeginAnimation(UIElement.OpacityProperty, away);
                    if (Theme.IPhone) miniMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(-PillH, Motion.T("island", 200)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } }); // (back into the big pill)
                    Moving(220);
                    miniScale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.6, Motion.T("island", 180)));
                    miniScale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.6, Motion.T("island", 180)));
                }
                else
                {
                    FillMini(second);
                    mini.Visibility = Visibility.Visible;
                    mini.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(1, Motion.T("island", 220)));
                    var pop = new DoubleAnimation(was ? 0.8 : Theme.IPhone ? 0.6 : 0.4, 1, Motion.T("island", 560)) { EasingFunction = new Spring() }; // (springs out of the pill's side)
                    miniScale.BeginAnimation(ScaleTransform.ScaleXProperty, pop);
                    miniScale.BeginAnimation(ScaleTransform.ScaleYProperty, pop);
                    // iPhone style: it pinches off the big pill, sliding out from under its end
                    if (Theme.IPhone && !was) miniMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(-PillH, 0, Motion.T("island", 620)) { EasingFunction = new Spring() });
                    Moving(640);
                }
            }
            if (second != null)
            {
                Glide(miniTint, ref miniTo, TintColor(second)); // (each time: the cover, the app or light / dark mode may have changed)
                Restyle();
                miniRing.Frac = MiniFrac(second);
            }
            int n = Math.Min(2, Math.Max(0, list.Count - 2));
            if (n != shownLayers)
            {
                shownLayers = n;
                Capsule.InvalidateArrange(); // (the islands window re-cuts to the plates)
                for (int i = 0; i < 2; i++)
                {
                    var a = new DoubleAnimation(i < n ? 1 - 0.3 * i : 0, Motion.T("island", 300)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
                    layers[i].BeginAnimation(UIElement.OpacityProperty, a);
                }
            }
        }

        void FillMini(string kind)
        {
            bool art = kind == "music" && Media.Art != null;
            if (art) miniArt.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill };
            miniArt.Visibility = art ? Visibility.Visible : Visibility.Collapsed;
            miniGlyph.Visibility = art ? Visibility.Collapsed : Visibility.Visible;
            string g = MiniGlyph(kind);
            miniGlyph.Text = g;
            miniGlyph.FontFamily = g.Length > 0 && g[0] < '' ? Symbols : Dropdown.Icons;
            Glide(miniTint, ref miniTo, TintColor(kind));
            Restyle();
            miniRing.Frac = MiniFrac(kind);
        }

        // A colour change fades over a moment (a new song, the front switching), never jumps
        static void Glide(SolidColorBrush b, ref Color now, Color to)
        {
            if (now == to) return;
            bool first = now.A == 0;
            now = to;
            if (first) { b.BeginAnimation(SolidColorBrush.ColorProperty, null); b.Color = to; return; }
            b.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, Motion.T("island", 420)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }

        // Each activity has its own colour on a neutral pill, like the iPhone's (icon, progress line, ring). Dynamic
        // where there's something to take it from: the song's cover, the call app (Discord blurple, WhatsApp green),
        // the game's icon. Light mode takes a deeper shade, so it reads on the pale pill.
        internal static Color TintColor(string kind)
        {
            Color ink = ((SolidColorBrush)Theme.Primary).Color;
            switch (kind)
            {
                case "alert": return Current != null && Current.alertRed ? Fixed("battery") : ink;
                case "music":
                    Color[] ac = ArtColors.Get();
                    if (ac != null) return ac[0];
                    if (Media.Art != null) return ink; // a black-and-white cover: white, as the bars
                    return AppColor(Media.App != null ? "shell:AppsFolder\\" + Media.App : null) ?? Fixed(kind);
                case "call":
                    return Brand(Calls.App) ?? AppColor(Calls.Aumid != null ? "shell:AppsFolder\\" + Calls.Aumid : Calls.Exe) ?? Fixed(kind);
                case "game":
                    return (GameSession.Active ? AppColor(GameSession.Exe) : null) ?? Fixed(kind);
            }
            return Fixed(kind);
        }

        // The call services' own colours (a browser call has no icon of its own: Chrome's would be wrong)
        static Color? Brand(string app)
        {
            string hex;
            switch (app ?? "")
            {
                case "Discord": hex = "#5865F2"; break;
                case "WhatsApp": hex = "#25D366"; break;
                case "Microsoft Teams": hex = "#7B83EB"; break;
                case "Zoom": hex = "#2D8CFF"; break;
                case "Google Meet": hex = "#00AC47"; break;
                case "Slack": hex = "#E01E5A"; break;
                case "Messenger": hex = "#0084FF"; break;
                case "Telegram": hex = "#26A5E4"; break;
                case "Skype": hex = "#00AFF0"; break;
                default: return null;
            }
            Color c = (Color)ColorConverter.ConvertFromString(hex);
            return Theme.Light ? Color.FromRgb((byte)(c.R * 0.8), (byte)(c.G * 0.8), (byte)(c.B * 0.8)) : c;
        }

        // An app's colour, read from its icon (as the bars read the cover); null when the icon is grey or missing
        static readonly Dictionary<string, Color?> appColors = new Dictionary<string, Color?>(StringComparer.OrdinalIgnoreCase);
        public static Color? AppColor(string parsing)
        {
            if (string.IsNullOrEmpty(parsing)) return null;
            string key = parsing + (Theme.Light ? "|l" : "|d");
            Color? c;
            if (appColors.TryGetValue(key, out c)) return c;
            c = null;
            try
            {
                var b = Glass.Icons.Get(parsing, 32) as BitmapSource;
                Color[] pair = b != null && b.PixelWidth > 0 ? ArtColors.From(b, Theme.Light) : null;
                if (pair != null) c = pair[0];
            }
            catch (Exception e) { Log.Write("app colour: " + e.Message); }
            if (appColors.Count > 64) appColors.Clear();
            appColors[key] = c;
            return c;
        }

        static readonly Dictionary<string, Color[]> tints = new Dictionary<string, Color[]>();
        static Color Fixed(string kind)
        {
            string dark, light;
            switch (kind)
            {
                case "call": case "charging": case "hotspot": dark = "#30D158"; light = "#28A745"; break;
                case "music": dark = "#FF375F"; light = "#E0244B"; break;
                case "timer": dark = "#FF9F0A"; light = "#E07C00"; break;
                case "stopwatch": dark = "#FFC53D"; light = "#C98A00"; break;
                case "calendar": case "battery": dark = "#FF453A"; light = "#E0302A"; break;
                case "game": dark = "#BF5AF2"; light = "#9B3FCC"; break;
                case "download": case "earbuds": case "bluetooth": case "vpn": dark = "#0A84FF"; light = "#0066D6"; break;
                case "copy": case "shelf": dark = "#7D7AFF"; light = "#5856D6"; break;
                case "rain": case "scores": dark = "#40C8E0"; light = "#1A93A8"; break;
                default: return ((SolidColorBrush)Theme.Primary).Color;
            }
            Color[] pair;
            if (!tints.TryGetValue(kind, out pair)) tints[kind] = pair = new[] { (Color)ColorConverter.ConvertFromString(dark), (Color)ColorConverter.ConvertFromString(light) };
            return pair[Theme.Light ? 1 : 0];
        }

        static string MiniGlyph(string kind)
        {
            switch (kind)
            {
                case "music": return "";
                case "timer": return "";
                case "stopwatch": return "";
                case "charging": return "";
                case "battery": return "";
                case "shelf": return "";
                case "calendar": return "";
                case "bluetooth": case "earbuds": return "";
                case "rain": return "☔";
                case "download": return "";
                case "copy": return "";
                case "call": return "";
                case "scores": return "⚽";
                case "game": return "";
                case "vpn": return "";
                case "hotspot": return "";
            }
            return "";
        }

        // The ring around the small pill: how far along it is (-1: no ring)
        double MiniFrac(string kind)
        {
            switch (kind)
            {
                case "download": return Downloads.List.Count > 0 ? Downloads.List[0].Frac : -1;
                case "copy": return Copies.Percent / 100.0;
                case "timer": return 1 - Countdown.Left.TotalSeconds / Math.Max(1, Countdown.Total.TotalSeconds);
                case "music": return Media.Art == null && Media.Duration.TotalSeconds > 0 ? Media.Position.TotalSeconds / Media.Duration.TotalSeconds : -1; // (the cover fills the small pill: no ring)
                case "earbuds": return Earbuds.Level / 100.0;
                case "charging": { var c = Charging(); return c == null ? -1 : Math.Min(1, c.Item1 / (double)c.Item2); }
            }
            return -1;
        }

        // A timer in its last 10 seconds breathes
        void Pulse(bool on)
        {
            if (on == pulsing) return;
            pulsing = on;
            if (on && Motion.On("island")) // (off: the timer just counts down, no breathing; a zero-length endless loop would spin)
            {
                var a = new DoubleAnimation(1, 1.05, TimeSpan.FromMilliseconds(500)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } };
                pillScale.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                pillScale.BeginAnimation(ScaleTransform.ScaleYProperty, a);
                Moving(10600); // (its last 10 s: cut only once a second, the island jumped between sizes)
            }
            else Bounce(pillScale, pillScale.ScaleX);
        }

        bool hiding;
        void Hide()
        {
            Pulse(false);
            if (card != null) card.Collapse();
            if (hiding || Capsule.Visibility != Visibility.Visible) return;
            hiding = true;
            shownFront = shownMini = null; shownLayers = -1;
            var a = new DoubleAnimation(0, Motion.T("island", 220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
            a.Completed += (s, e) =>
            {
                if (!hiding) return; // (something came on meanwhile: ShowFront faded it back)
                hiding = false;
                Capsule.Visibility = Visibility.Collapsed;
                mini.Visibility = Visibility.Collapsed; mini.Opacity = 0;
                foreach (Border l in layers) { l.BeginAnimation(UIElement.OpacityProperty, null); l.Opacity = 0; }
            };
            Capsule.BeginAnimation(UIElement.OpacityProperty, a);
            var shrink = new DoubleAnimation(0.9, Motion.T("island", 220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
            pillScale.BeginAnimation(ScaleTransform.ScaleXProperty, shrink);
            pillScale.BeginAnimation(ScaleTransform.ScaleYProperty, shrink);
            Moving(240);
        }

        // Width changes glide. The pill's right edge stays put (the small pill and the icons right of it don't move: it
        // grows and shrinks to the left). FLIP: laid out once at the wider of the two widths; what shows is a rounded clip
        // gliding from the old width to the new, the content riding its left edge; laid out at the new width when it lands.
        // Per frame only the clips and a transform change: no layout pass
        readonly RectangleGeometry pillClip = new RectangleGeometry { RadiusX = PillH / 2, RadiusY = PillH / 2 };
        readonly TranslateTransform rowMove = new TranslateTransform();
        int grows;
        void GrowTo(Action change)
        {
            double from = pill.ActualWidth;
            change();
            if (from <= 0 || Capsule.Visibility != Visibility.Visible) return;
            EndGrow(); // (a glide still running lands first)
            pill.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            double to = pill.DesiredSize.Width;
            bool smooth = Motion.Rich("island"); // (the picked look: a smooth 350 ms Standard morph, no overshoot)
            double ms = Motion.T("island", smooth ? 350 : 420).TotalMilliseconds;
            if (Math.Abs(to - from) < 0.5 || ms <= 0) return;
            IEasingFunction ease = smooth ? (IEasingFunction)Motion.Standard : new Spring();
            double wide = Math.Max(from, to);
            pill.Width = wide;
            pill.Clip = pillClip;
            pill.Child.RenderTransform = rowMove;
            int n = grows;
            TimeSpan? began = null;
            EventHandler frame = null;
            frame = (s, e) =>
            {
                if (n != grows) { CompositionTarget.Rendering -= frame; return; } // (another change took over)
                TimeSpan now = ((RenderingEventArgs)e).RenderingTime;
                if (!began.HasValue) began = now;
                double t = Math.Min(1, (now - began.Value).TotalMilliseconds / ms), w = Math.Max(0, from + (to - from) * ease.Ease(t)), x = wide - w;
                pillClip.Rect = new Rect(x, 0, w, PillH);
                rowMove.X = x;
                for (int i = 0; i < layers.Length; i++) ((RectangleGeometry)layers[i].Clip).Rect = new Rect(x, PillH - 1.5, Math.Max(0, w - 14 * (i + 1)), 1.5); // (the plates under it follow)
                if (t < 1) return;
                CompositionTarget.Rendering -= frame;
                EndGrow();
            };
            CompositionTarget.Rendering += frame;
            Moving((int)ms); // (islands: the window's shape follows)
        }

        void EndGrow()
        {
            grows++;
            pill.Width = double.NaN;
            pill.Clip = null;
            rowMove.X = 0;
            for (int i = 0; i < layers.Length; i++) ((RectangleGeometry)layers[i].Clip).Rect = new Rect(0, PillH - 1.5, 10000, 1.5);
        }

        // ---------------------------------------------------------- card

        public void CloseCard() { if (card != null) card.Collapse(); }

        // A click: opens the card (or keeps a hover-opened one open); the pill again closes it. hover: opened by resting
        // the mouse on it (it doesn't take the keyboard, and closes when the mouse leaves)
        void Open(string kind, bool hover)
        {
            if (card != null)
            {
                if (!hover && card.Hovering) { card.Pin(); return; }
                if (!hover) card.Collapse();
                return;
            }
            if (kind == null || !since.ContainsKey(kind)) return;
            Rect at = kind == shownMini && hover ? MiniRect() : Rect();
            long t0 = Perf.Now();
            card = new NowCard(this, at, kind, hover);
            Perf.Span("card: made (content + window)", t0); t0 = Perf.Now();
            card.Closed += (s, e) => { card = null; GlassWindow.Fade(Capsule, 1, 160); };
            card.Show();
            Perf.Span("card: Show", t0);
        }

        void Open() { Open(order.Count > 0 ? order[0] : null, false); }

        public void OpenForShot(string kind) { if (card != null) card.Close(); if (kind != null) Event(kind); Open(); } // --shot

        public Rect Rect() { return ScreenRect(pill); }
        public Rect MiniRect() { return mini.IsVisible ? ScreenRect(mini) : System.Windows.Rect.Empty; }

        static Rect ScreenRect(FrameworkElement e)
        {
            Point p = e.PointToScreen(new Point(0, 0));
            double dpi = MenuBar.Current.Dpi;
            return new Rect(p.X / dpi, p.Y / dpi, e.ActualWidth, e.ActualHeight);
        }

        // The mouse is on this element (screen pixels both: a file drop tells WPF nothing about where the mouse is)
        static bool Under(FrameworkElement e)
        {
            POINT m; Native.GetCursorPos(out m);
            Point p = e.PointToScreen(new Point(0, 0));
            double dpi = MenuBar.Current.Dpi;
            return m.X >= p.X - 4 && m.X <= p.X + (e.ActualWidth + 4) * dpi && m.Y >= p.Y - 4 && m.Y <= p.Y + (e.ActualHeight + 4) * dpi;
        }

        // The mouse is over the pills (the card stays open while it's there)
        public bool MouseOverPills() { return Capsule.IsMouseOver; }

        public void CapsuleBack() { GlassWindow.Fade(Capsule, 1, 160); }

        // ---------------------------------------------------------- shelf: files dropped on the menu bar

        // A side pill takes files dropped right on it (true: taken); everything else goes on the shelf
        public Func<List<string>, bool> SideDrop;

        public void Drop(List<string> files)
        {
            dropHint = false;
            if (SideDrop != null && Side.IsVisible && Under(Side) && SideDrop(files)) { Update(); return; }
            foreach (string f in files) { if (!Shelf.Contains(f, StringComparer.OrdinalIgnoreCase)) Shelf.Add(f); shelvedAt[f] = DateTime.UtcNow; }
            Event("shelf");
        }

        // While a file is dragged over the bar (Windows tells an admin window nothing until the drop), the capsule says where to drop
        public void DragOver(bool over)
        {
            if (over == dropHint) return;
            dropHint = over;
            Update(); // (ShowFront fades the capsule in)
        }
    }

    // The small pill's progress ring (drawn, not a control: a few arcs per second at most)
    public class Ring : FrameworkElement
    {
        public Brush Stroke = Brushes.White;
        double frac = -1;
        public double Frac { get { return frac; } set { double v = value < 0 ? -1 : Math.Min(1, value); if (Math.Abs(v - frac) < 0.004) return; frac = v; InvalidateVisual(); } }

        protected override void OnRender(DrawingContext dc)
        {
            if (frac < 0) return;
            double r = Math.Min(ActualWidth, ActualHeight) / 2 - 1.2;
            var c = new Point(ActualWidth / 2, ActualHeight / 2);
            var back = new Pen(Stroke, 2) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
            dc.PushOpacity(0.22); dc.DrawEllipse(null, back, c, r, r); dc.Pop();
            if (frac <= 0) return;
            if (frac >= 0.999) { dc.DrawEllipse(null, back, c, r, r); return; }
            double a = frac * 2 * Math.PI;
            var end = new Point(c.X + r * Math.Sin(a), c.Y - r * Math.Cos(a));
            var g = new StreamGeometry();
            using (var ctx = g.Open())
            {
                ctx.BeginFigure(new Point(c.X, c.Y - r), false, false);
                ctx.ArcTo(end, new Size(r, r), 0, frac > 0.5, SweepDirection.Clockwise, true, false);
            }
            g.Freeze();
            dc.DrawGeometry(null, back, g);
        }
    }

    // ---------------------------------------------------------------- the card that grows out of the capsule

    public class NowCard : GlassWindow
    {
        readonly NowBar bar;
        Rect from; // the capsule, in this window's Root coordinates
        readonly double capTop, rootW; // the capsule's top on screen; the window's inner width
        Rect shape, target, start;
        double radius, radiusFrom, radiusTo;
        TimeSpan began; bool fresh, morphSmooth; int fadeMode; double morphDur = 1; static readonly Spring MorphSpring = new Spring(); // the morph: its start (frame clock), timed from the first frame, how the content fades
        bool closing, morphing;
        readonly Grid content = new Grid();
        readonly DispatcherTimer live = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
        Action refresh = () => { };
        const double W = 360, MaxH = 330, Gap = 6; // W: the widest card (the window is made that wide)
        double CardW { get { return kindShown == "music" ? 300 : W; } } // the music player is narrower
        double Corner { get { return kindShown == "music" ? 26 : 24; } }

        public bool Hovering; // opened by resting the mouse on a pill: doesn't take the keyboard, closes when the mouse leaves
        readonly DispatcherTimer away = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(120) };
        int outside;

        public NowCard(NowBar bar, Rect capsule, string kind, bool hover)
        {
            this.bar = bar;
            MotionArea = "island";
            Hovering = hover;
            GpuSeeThrough = true; // (the morph out of the pill was copied by the CPU each frame: it stuttered)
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
            Loaded += (s, e) => Begin(Target(), Corner, 1); // (the base class read the backdrop first: nothing re-reads it while it moves)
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
                        if (pid == Native.Pid) Activate(); else Collapse();
                    }), DispatcherPriority.Input);
                };
                GlassMenu.MenuClosed += back;
            }), DispatcherPriority.Input);
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Collapse(); };
            MouseWheel += (s, e) => bar.CapsuleWheel(e.Delta);
            live.Tick += (s, e) =>
            {
                refresh();
                Wash(); // (a new song's cover, light / dark mode)
                // The card's content grew or shrank (lyrics arrived, a file left the shelf): reshape to it
                if (closing) return;
                Rect t = Target();
                if (!morphing && Math.Abs(t.Height - target.Height) > 6) { Fit(t.Bottom); Begin(t, Corner); }
            };
            Closed += (s, e) => { live.Stop(); away.Stop(); CompositionTarget.Rendering -= Frame; };
            ContentRendered += (s, e) => { if (Hovering) away.Start(); else TakeKeyboard(); };
            // A hover card closes once the mouse has been off both the card and the pills for ~0.35 s
            away.Tick += (s, e) =>
            {
                if (!Hovering || closing) { away.Stop(); return; }
                POINT p; Native.GetCursorPos(out p);
                double dpi = Dpi;
                var r = new Rect(Left + Shadow + shape.Left - 10, Top + Shadow + shape.Top - 10, shape.Width + 20, shape.Height + 20);
                bool over = r.Contains(new Point(p.X / dpi, p.Y / dpi)) || bar.MouseOverPills();
                outside = over ? 0 : outside + 1;
                if (outside >= 3) Collapse();
            };
        }

        void TakeKeyboard()
        {
            Native.TakeForeground(Handle); // Alt tap: Glass may take the foreground (for Esc and click-away)
            Activate();
        }

        // Clicked while hover-opened: it stays open (Esc or a click elsewhere closes it, as for a clicked card)
        public void Pin()
        {
            if (!Hovering || closing) return;
            Hovering = false;
            away.Stop();
            TakeKeyboard();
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
            content.Measure(new Size(CardW, double.PositiveInfinity));
            // (DesiredSize counts the margin the morph places the content with: once open, every card grew by that much
            // empty glass at the bottom on its next refresh)
            double h = Math.Min(MaxH, content.DesiredSize.Height - content.Margin.Top - content.Margin.Bottom);
            double x = Math.Max(0, Math.Min(rootW - CardW, from.Left + from.Width / 2 - CardW / 2));
            return new Rect(x, MenuBar.BarHeight + Gap - capTop, CardW, h); // just under the bar
        }

        // Fills the card for an activity (switching while open cross-fades and re-shapes)
        public void Show(string kind)
        {
            kindShown = kind; // (first: the card's width and corner follow it)
            long t1 = Perf.Now();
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
                case "call": body = CallCard(); break;
                case "copy": body = CopyCard(); break;
                case "stopwatch": body = StopwatchCard(); break;
                case "scores": body = ScoresCard(); break;
                case "game": body = GameCard(); break;
                case "earbuds": body = EarbudsCard(); break;
                case "battery": body = ChargeCard(); break;
                case "vpn": case "hotspot": body = NetCard(kind); break;
                default: body = ShelfCard(); break;
            }
            Perf.Span("card: content built", t1);
            bool music = kind == "music";
            var wrap = new Border { Width = CardW, Padding = music ? new Thickness(18, 18, 18, 14) : new Thickness(16, 14, 16, 14), Child = body };
            Wash();
            content.Children.Clear();
            if (music) content.Children.Add(artWash); // (under the player: a gradient of the cover's colours, clipped with the card as it morphs)
            content.Children.Add(wrap);
            live.Start();
            long t2 = Perf.Now();
            refresh();
            Perf.Span("card: first refresh", t2);
            if (IsLoaded && !closing) { content.Opacity = 0; Rect t = Target(); Fit(t.Bottom); Begin(t, Corner, 2); }
        }

        // iPhone style: the card's glass takes its activity's colour (the song's cover, the call app's, the game's...),
        // deep enough under white text; grey colours leave the glass as it is
        string kindShown;
        protected override bool OwnTint { get { return true; } } // (its activity's colour, not Settings > General "Glass colour")
        void Wash()
        {
            if (kindShown == null) return;
            if (!Theme.IPhone) { GlassTint(Colors.Black, 0); return; } // (switched off while open: back to plain glass)
            Color c = NowBar.TintColor(kindShown);
            bool grey = Math.Max(c.R, Math.Max(c.G, c.B)) - Math.Min(c.R, Math.Min(c.G, c.B)) < 40;
            if (Theme.Light) GlassTint(c, grey ? 0 : 0.2);
            else GlassTint(Color.FromRgb((byte)(c.R * 0.5), (byte)(c.G * 0.5), (byte)(c.B * 0.5)), grey ? 0 : 0.45);
        }

        // ---------------------------------------------------------- the morph: one spring for size, place and corners

        // fade: 0 a resize (the content stays), 1 opening (fades in once half open), 2 another activity (fades in at once)
        void Begin(Rect to, double r, int fade = 0)
        {
            start = shape; target = to; radiusFrom = radius; radiusTo = r;
            fresh = true; // (timed from the first frame it draws)
            fadeMode = fade;
            morphSmooth = Motion.Rich("island"); // (read once, not every frame)
            morphDur = !Motion.On("island") ? 1 : Motion.Ms("island", closing ? 300 : morphSmooth ? 350 : 460);
            morphing = true;
            CutTo(Rect.Union(start, target)); // (the window's shape: once for the whole morph, see PlaceGlassAt)
            CompositionTarget.Rendering -= Frame;
            CompositionTarget.Rendering += Frame;
        }

        public void Collapse()
        {
            if (closing) return;
            closing = true;
            live.Stop();
            // back into the pill where it is now (its label may have grown since the card opened)
            Rect c = bar.Rect(), m = bar.MiniRect();
            double was = from.Left + Left + Shadow; // (opened from the small pill: back into that one)
            if (m.Width > 0 && Math.Abs(m.Left - was) < Math.Abs(c.Left - was)) c = m;
            if (c.Width > 0) from = new Rect(c.Left - Left - Shadow, c.Top - Top - Shadow, c.Width, c.Height);
            Begin(from, from.Height / 2);
        }

        void Frame(object s, EventArgs e)
        {
            TimeSpan now = ((RenderingEventArgs)e).RenderingTime; // (the frame's own clock: DateTime moves in 15.6 ms steps, the morph juddered)
            if (fresh) { fresh = false; began = now; }
            double ms = (now - began).TotalMilliseconds;
            double t = Math.Min(1, ms / morphDur);
            double p = closing ? 1 - Math.Pow(1 - t, 3) : morphSmooth ? Motion.Standard.Ease(t) : MorphSpring.Ease(t); // picked: smooth, no overshoot; Classic springs; closing eases in
            shape = new Rect(Lerp(start.Left, target.Left, p), Lerp(start.Top, target.Top, p), Math.Max(1, Lerp(start.Width, target.Width, p)), Math.Max(1, Lerp(start.Height, target.Height, p)));
            radius = Lerp(radiusFrom, radiusTo, Math.Min(1, p));
            PlaceGlassAt(shape, radius, t >= 1);
            if (content.Clip != morphClip) content.Clip = morphClip; // (one geometry, moved each frame: no new object per frame)
            morphClip.Rect = new Rect(shape.Left - target.Left, shape.Top - target.Top, shape.Width, shape.Height);
            morphClip.RadiusX = morphClip.RadiusY = radius;
            content.Margin = new Thickness(target.Left, target.Top, 0, 0);
            // Content: fades in once the card is half open; out quickly when closing
            if (closing) { content.Opacity = Math.Max(0, 1 - t * 2.5); Opacity = Math.Min(1, (1 - t) * 3); } // (the glass fades as it lands: no pop)
            else if (fadeMode == 1) content.Opacity = Math.Max(0, Math.Min(1, (t - 0.25) / 0.45));
            else if (fadeMode == 2) content.Opacity = Math.Min(1, t / 0.3);
            if (t < 1) return;
            CompositionTarget.Rendering -= Frame;
            morphing = false;
            if (!closing) Fit(target.Bottom); // a card that shrank: the window follows
            if (closing) { bar.CapsuleBack(); Close(); }
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
        readonly RectangleGeometry morphClip = new RectangleGeometry();

        // ---------------------------------------------------------- the four cards

        // The music player: the art with a soft shadow; title, "Artist · Album" and "♪ App → output"; a seek bar; shuffle, back,
        // a big white play / pause, next and the sleep timer; the line being sung. Its glass carries a gradient of the
        // cover's colours (artWash). Like isn't offered: Windows' media controls give no app a like / rating switch.
        readonly Border artWash = new Border { IsHitTestVisible = false };
        UIElement MusicCard()
        {
            var col = new StackPanel();
            var top = new DockPanel();
            var art = new Border { Width = 58, Height = 58, CornerRadius = new CornerRadius(12), Background = Theme.Fill };
            // its shadow: two soft dark plates under it, a little lower (a shadow effect kept GPU memory growing with each open)
            var artBox = new Grid { Width = 58, Height = 58, Margin = new Thickness(0, 0, 12, 0) };
            artBox.Children.Add(new Border { CornerRadius = new CornerRadius(16), Background = new SolidColorBrush(Color.FromArgb(22, 0, 0, 0)), Margin = new Thickness(-4, -1, -4, -7), IsHitTestVisible = false });
            artBox.Children.Add(new Border { CornerRadius = new CornerRadius(14), Background = new SolidColorBrush(Color.FromArgb(34, 0, 0, 0)), Margin = new Thickness(-2, 0, -2, -4), IsHitTestVisible = false });
            artBox.Children.Add(art);
            DockPanel.SetDock(artBox, System.Windows.Controls.Dock.Left);
            top.Children.Add(artBox);
            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var title = Dropdown.Text("", 15, Theme.Primary, true);
            title.FontWeight = FontWeights.Bold;
            var artist = Dropdown.Text("", 12.5, Theme.Secondary, false);
            var accent = new SolidColorBrush(((SolidColorBrush)Theme.Accent).Color); // (the cover's colour; glides with the song)
            var source = Dropdown.Text("", 11.5, accent, true); // "♪ Spotify → Headphones": the app playing it (a click opens it) and where it plays
            source.Margin = new Thickness(0, 3, 0, 0);
            source.Cursor = Cursors.Hand;
            AppEntry shownEntry = null;
            source.MouseLeftButtonUp += (s, e) => { e.Handled = true; if (shownEntry == null) return; Collapse(); Catalog.Launch(shownEntry); };
            names.Children.Add(title); names.Children.Add(artist); names.Children.Add(source);
            top.Children.Add(names);
            col.Children.Add(top);
            // Seek bar: drag (or click) to a place; the song jumps there when you let go. The fill is a transform: no layout
            var track = new Grid { Height = 14, Margin = new Thickness(0, 14, 0, 0), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var rail = new Grid { Height = 4, VerticalAlignment = VerticalAlignment.Center };
            rail.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Theme.FillHover });
            var fillMove = new TranslateTransform();
            rail.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Theme.Primary, RenderTransform = fillMove });
            rail.SizeChanged += (s, e) => rail.Clip = new RectangleGeometry(new Rect(0, 0, rail.ActualWidth, 4), 2, 2);
            track.Children.Add(rail);
            double drag = -1; // where it's being dragged to (0..1), -1: not dragging
            Func<MouseEventArgs, double> under = e => track.ActualWidth > 0 ? Math.Max(0, Math.Min(1, e.GetPosition(track).X / track.ActualWidth)) : 0;
            track.MouseLeftButtonDown += (s, e) => { e.Handled = true; track.CaptureMouse(); drag = under(e); refresh(); };
            track.MouseMove += (s, e) => { if (!track.IsMouseCaptured) return; drag = under(e); refresh(); };
            track.MouseLeftButtonUp += (s, e) =>
            {
                e.Handled = true;
                double to = drag;
                drag = -1;
                track.ReleaseMouseCapture();
                if (to >= 0 && Media.Duration.TotalSeconds > 0) Media.Seek(TimeSpan.FromSeconds(Media.Duration.TotalSeconds * to));
                refresh();
            };
            track.LostMouseCapture += (s, e) => drag = -1;
            col.Children.Add(track);
            var times = new DockPanel();
            var at = Dropdown.Text("", 11, Theme.Secondary, false);
            var left = Dropdown.Text("", 11, Theme.Secondary, false);
            DockPanel.SetDock(left, System.Windows.Controls.Dock.Right);
            times.Children.Add(left); times.Children.Add(at);
            col.Children.Add(times);
            // shuffle, back, the big white play / pause, next, and the sleep timer's moon (the play button stays in the middle)
            var controls = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var shuffle = Button("", 14, () => { if (Media.Shuffle != null) Media.SetShuffle(!Media.Shuffle.Value); });
            shuffle.ToolTip = "Shuffle";
            controls.Children.Add(shuffle);
            controls.Children.Add(Button("", 17, Media.Previous));
            var playGlyph = Dropdown.Glyph("", 18, Brushes.Black);
            var play = new Border { Width = 46, Height = 46, CornerRadius = new CornerRadius(23), Background = Brushes.White, Child = playGlyph, Cursor = Cursors.Hand, Margin = new Thickness(6, 0, 6, 0) };
            play.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { Media.Toggle(); } catch (Exception ex) { Log.Write(ex); } };
            Theme.Pressable(play);
            controls.Children.Add(play);
            controls.Children.Add(Button("", 17, Media.Next));
            // Sleep timer: the moon. A tap swaps the controls for the choices in the same row (the card doesn't grow); a
            // choice swaps them back. While it runs, the moon is lit with the minutes left.
            var playRow = new Grid { Margin = new Thickness(0, 2, 0, 0) };
            playRow.Children.Add(controls);
            var choices = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Opacity = 0, Visibility = Visibility.Collapsed };
            var moonGlyph = Dropdown.Glyph("", 13, Theme.Secondary);
            var moonLeft = Dropdown.Text("", 11, Theme.Secondary, false);
            moonLeft.VerticalAlignment = VerticalAlignment.Center;
            moonLeft.Margin = new Thickness(0, 0, 4, 1);
            var moonRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            moonRow.Children.Add(moonLeft); moonRow.Children.Add(moonGlyph);
            var moon = Theme.Hover(new Border { MinWidth = 40, Height = 36, Padding = new Thickness(6, 0, 6, 0), CornerRadius = new CornerRadius(10), Child = moonRow, Cursor = Cursors.Hand,
                VerticalAlignment = VerticalAlignment.Center, ToolTip = "Sleep timer" }, Brushes.Transparent);
            controls.Children.Add(moon);
            bool picking = false;
            Action<bool> pick = open =>
            {
                picking = open;
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                UIElement show = open ? (UIElement)choices : controls, hide = open ? (UIElement)controls : choices;
                show.Visibility = Visibility.Visible;
                show.IsHitTestVisible = true; hide.IsHitTestVisible = false;
                show.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(1, Motion.T("island", 200)) { EasingFunction = ease });
                hide.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, Motion.T("island", 140)) { EasingFunction = ease });
            };
            foreach (int m in new[] { 15, 30, 60, 0 })
            {
                int mins = m;
                var c = Pill(m == 0 ? "Off" : m == 60 ? "1 hr" : m + " min", () => { SleepTimer.Set(mins); pick(false); });
                c.Margin = new Thickness(3, 0, 3, 0);
                choices.Children.Add(c);
            }
            moon.MouseLeftButtonUp += (s, e) => { e.Handled = true; pick(!picking); };
            playRow.Children.Add(choices);
            col.Children.Add(playRow);
            // The line being sung glides in (two lines tall, so the card doesn't change size with each line); right-click: timing
            var lyric = new TextBlock { FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.Bold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap,
                TextTrimming = TextTrimming.CharacterEllipsis, Height = 42, Margin = new Thickness(0, 10, 0, 0), Visibility = Visibility.Collapsed, Background = Brushes.Transparent };
            lyric.MouseRightButtonUp += (s, e) => { e.Handled = true; LyricReel.Timing(lyric); };
            col.Children.Add(lyric);
            ImageSource shownArt = null;
            string shownApp = "", shownLine = null;
            Color[] shownColors = null;
            bool colorsRead = false;
            int lineAt = -2;
            refresh = () =>
            {
                if (Media.App != shownApp)
                {
                    shownApp = Media.App;
                    shownEntry = SourceApp(Media.App, null);
                }
                string app = shownEntry != null ? shownEntry.Name : Media.App == null ? "Music" : System.IO.Path.GetFileNameWithoutExtension(Media.App.Split('!')[0]);
                string output = Volume.ShortName(Volume.OutputName());
                string line = "♪  " + app + (output != null ? "  →  " + output : "");
                if (line != shownLine) { shownLine = line; source.Text = line; }
                title.Text = Media.Title ?? "";
                artist.Text = (Media.Artist ?? "") + (Media.Album != null && Media.Album != Media.Artist ? "  ·  " + Media.Album : "");
                if (Media.Art != shownArt) { shownArt = Media.Art; art.Background = Media.Art != null ? (Brush)new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill } : Theme.Fill; } // (by the picture, not the title: a song without one showed the last cover)
                Color[] cc = ArtColors.Get();
                if (cc != shownColors || !colorsRead)
                {
                    shownColors = cc; colorsRead = true;
                    ArtColors.Tint(artWash, Corner, 1.6); // the card's gradient: the cover's two colours (none for a grey cover)
                    Motion.Tint(accent, cc != null ? cc[0] : ((SolidColorBrush)Theme.Accent).Color, "island", 500);
                }
                playGlyph.Text = Media.Playing ? "" : "";
                shuffle.Visibility = Media.Shuffle == null ? Visibility.Hidden : Visibility.Visible; // (hidden, not gone: the play button stays centred)
                ((TextBlock)shuffle.Child).Foreground = Media.Shuffle == true ? accent : Theme.Secondary;
                int sl = SleepTimer.MinutesLeft();
                string st = sl > 0 ? sl + "m" : "";
                if (moonLeft.Text != st) { moonLeft.Text = st; moonGlyph.Foreground = sl > 0 ? Theme.Accent : Theme.Secondary; moonLeft.Foreground = moonGlyph.Foreground; }
                TimeSpan p = Media.Position, d = Media.Duration;
                if (drag >= 0 && d.TotalSeconds > 0) p = TimeSpan.FromSeconds(d.TotalSeconds * drag);
                double frac = d.TotalSeconds > 0 ? Math.Min(1, p.TotalSeconds / d.TotalSeconds) : 0;
                fillMove.X = (frac - 1) * rail.ActualWidth;
                at.Text = Countdown.Text(p);
                left.Text = d > TimeSpan.Zero ? "-" + Countdown.Text(d - p) : "";
                // the line being sung (as the Now Playing widget does): a new line rises in, its words light up as it's sung
                List<Lyrics.Line> l = Lyrics.Current;
                Visibility lv = l == null ? Visibility.Collapsed : Visibility.Visible;
                if (lyric.Visibility != lv) lyric.Visibility = lv;
                if (l == null) { lineAt = -2; return; }
                TimeSpan t = Media.Position + Lyrics.Offset + TimeSpan.FromMilliseconds(250); // a hair early reads better
                int i = Lyrics.At(l, t);
                string text = i >= 0 ? l[i].Text : "";
                if (i != lineAt)
                {
                    lineAt = i;
                    Glide(lyric, text.Length > 0 ? text : "♪"); // (a note through the intro and instrumental parts)
                    lyric.Tag = null; // (the word-by-word colouring starts over)
                }
                if (text.Length > 0)
                {
                    TimeSpan end = i + 1 < l.Count ? l[i + 1].At : l[i].At + TimeSpan.FromSeconds(5);
                    LyricReel.Words(lyric, text, (t - l[i].At).TotalSeconds / Math.Max(0.3, Math.Min((end - l[i].At).TotalSeconds, 0.9 + 0.075 * text.Length)));
                }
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
                bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online; // (the low-battery card too: Status() assumes the charger is in)
                int secs = ps.BatteryLifeRemaining;
                big.Text = pct + "%";
                line.Text = plugged ? Charge.Status(pct, charging) : "On battery" + (secs > 0 ? "  ·  " + Charge.Short(TimeSpan.FromSeconds(secs)) + " left" : "");
                bar.Item2(Math.Min(1, pct / (plugged ? (double)limit : 100)));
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

        // ---------------------------------------------------------- the newer cards

        static TextBlock Big(double size) { return new TextBlock { FontFamily = Theme.Display, FontSize = size, FontWeight = FontWeights.Light, Foreground = Theme.Primary }; }

        static StackPanel Buttons() { return new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-6, 10, 0, 0) }; }

        // A call: who, how long, and the mic switch (the app keeps its own mute too)
        UIElement CallCard()
        {
            var col = new StackPanel();
            var who = Dropdown.Text(Calls.App ?? "Call", 15, Theme.Primary, true);
            var time = Big(36);
            col.Children.Add(who);
            col.Children.Add(time);
            var row = Buttons();
            var mute = Pill("", () => Calls.ToggleMute());
            row.Children.Add(mute);
            AppEntry app = SourceApp(Calls.Aumid ?? (Calls.Exe != null ? System.IO.Path.GetFileName(Calls.Exe) : null), Calls.App);
            if (app != null) row.Children.Add(AppChip(app, "Open " + app.Name, null));
            col.Children.Add(row);
            refresh = () =>
            {
                if (!Calls.Active) { Collapse(); return; }
                time.Text = Countdown.Text(DateTime.UtcNow - Calls.Since);
                string m = Calls.MicMuted ? "Unmute mic" : "Mute mic";
                if (((TextBlock)mute.Child).Text != m) ((TextBlock)mute.Child).Text = m;
            };
            return col;
        }

        UIElement CopyCard()
        {
            var col = new StackPanel();
            col.Children.Add(Dropdown.Text("Copying files", 14, Theme.Primary, true));
            var big = Big(36);
            col.Children.Add(big);
            var bar = Progress();
            col.Children.Add(bar.Item1);
            var row = Buttons();
            row.Children.Add(Pill("Show progress window", () => { Collapse(); Copies.Open(); }));
            col.Children.Add(row);
            refresh = () =>
            {
                if (!Copies.Active) { Collapse(); return; }
                big.Text = Copies.Percent >= 0 ? Copies.Percent + "%" : "…";
                bar.Item2(Math.Max(0, Copies.Percent) / 100.0);
            };
            return col;
        }

        UIElement StopwatchCard()
        {
            var col = new StackPanel();
            var big = Big(40);
            col.Children.Add(big);
            var laps = new StackPanel { Margin = new Thickness(0, 4, 0, 0) };
            col.Children.Add(laps);
            var row = Buttons();
            var pause = Pill("", () => LapWatch.Pause(!LapWatch.Paused));
            row.Children.Add(pause);
            row.Children.Add(Pill("Lap", () => LapWatch.Lap()));
            row.Children.Add(Pill("Reset", () => { LapWatch.Reset(); Collapse(); }));
            col.Children.Add(row);
            int shownLaps = -1;
            refresh = () =>
            {
                if (!LapWatch.Running) { Collapse(); return; }
                TimeSpan t = LapWatch.Elapsed;
                big.Text = Countdown.Text(t) + (t.TotalHours < 1 ? "." + (t.Milliseconds / 100) : "");
                ((TextBlock)pause.Child).Text = LapWatch.Paused ? "Resume" : "Pause";
                if (LapWatch.Laps.Count == shownLaps) return;
                shownLaps = LapWatch.Laps.Count;
                laps.Children.Clear();
                for (int i = LapWatch.Laps.Count - 1; i >= 0 && i >= LapWatch.Laps.Count - 5; i--) // the newest five, newest first
                {
                    var line = new DockPanel { Margin = new Thickness(0, 2, 0, 0) };
                    var right = Dropdown.Text(Countdown.Text(LapWatch.Laps[i]), 12.5, Theme.Primary, false);
                    DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
                    line.Children.Add(right);
                    line.Children.Add(Dropdown.Text("Lap " + (i + 1), 12.5, Theme.Secondary, false));
                    laps.Children.Add(line);
                }
            };
            return col;
        }

        UIElement ScoresCard()
        {
            var col = new StackPanel();
            var league = Dropdown.Text("", 11.5, Theme.Secondary, false);
            col.Children.Add(league);
            var grid = new Grid { Margin = new Thickness(0, 6, 0, 0) };
            grid.ColumnDefinitions.Add(new ColumnDefinition()); grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto }); grid.ColumnDefinitions.Add(new ColumnDefinition());
            var home = Dropdown.Text("", 14, Theme.Primary, true); home.HorizontalAlignment = HorizontalAlignment.Left; home.VerticalAlignment = VerticalAlignment.Center;
            var away = Dropdown.Text("", 14, Theme.Primary, true); away.HorizontalAlignment = HorizontalAlignment.Right; away.VerticalAlignment = VerticalAlignment.Center;
            var score = Big(34); score.Margin = new Thickness(12, 0, 12, 0);
            Grid.SetColumn(score, 1); Grid.SetColumn(away, 2);
            grid.Children.Add(home); grid.Children.Add(score); grid.Children.Add(away);
            col.Children.Add(grid);
            var clock = Dropdown.Text("", 12.5, Theme.Secondary, false);
            clock.HorizontalAlignment = HorizontalAlignment.Center;
            col.Children.Add(clock);
            refresh = () =>
            {
                if (!Scores.Active) { Collapse(); return; }
                league.Text = Scores.League ?? "";
                home.Text = Scores.Home ?? ""; away.Text = Scores.Away ?? "";
                Glide(score, Scores.HomeScore + " – " + Scores.AwayScore);
                clock.Text = (Scores.Live ? "● Live  ·  " : "") + Scores.Clock;
            };
            return col;
        }

        UIElement GameCard()
        {
            var col = new StackPanel();
            var name = Dropdown.Text("", 15, Theme.Primary, true);
            var big = Big(36);
            var mode = Dropdown.Text("", 12.5, Theme.Secondary, false);
            col.Children.Add(name); col.Children.Add(big); col.Children.Add(mode);
            refresh = () =>
            {
                if (GameSession.Active) { name.Text = GameSession.Name ?? "Game"; big.Text = Countdown.Text(DateTime.UtcNow - GameSession.Since); mode.Text = GameSession.Mode != null ? "Power mode: " + GameSession.Mode : ""; }
                else if (DateTime.UtcNow < GameSession.LastUntil) { name.Text = GameSession.LastName ?? "Game"; big.Text = "Played " + Charge.Short(GameSession.LastPlayed); mode.Text = ""; }
                else Collapse();
            };
            return col;
        }

        UIElement EarbudsCard()
        {
            var col = new StackPanel();
            var name = Dropdown.Text("", 15, Theme.Primary, true);
            var big = Big(36);
            col.Children.Add(name); col.Children.Add(big);
            var bar = Progress();
            col.Children.Add(bar.Item1);
            var row = Buttons();
            row.Children.Add(Pill("Bluetooth settings", () => { Collapse(); Catalog.Open("ms-settings:bluetooth"); }));
            col.Children.Add(row);
            refresh = () =>
            {
                if (!Earbuds.Connected) { Collapse(); return; }
                name.Text = Earbuds.Name ?? "";
                big.Text = Earbuds.Level >= 0 ? Earbuds.Level + "%" : "Connected";
                bar.Item2(Math.Max(0, Earbuds.Level) / 100.0);
            };
            return col;
        }

        UIElement NetCard(string kind)
        {
            var col = new StackPanel();
            var title = Dropdown.Text("", 15, Theme.Primary, true);
            var line = Dropdown.Text("", 12.5, Theme.Secondary, false);
            col.Children.Add(title); col.Children.Add(line);
            var row = Buttons();
            row.Children.Add(Pill(kind == "vpn" ? "VPN settings" : "Hotspot settings", () => { Collapse(); Catalog.Open(kind == "vpn" ? "ms-settings:network-vpn" : "ms-settings:network-mobilehotspot"); }));
            col.Children.Add(row);
            refresh = () =>
            {
                if (kind == "vpn") { if (NetStatus.Vpn == null) { Collapse(); return; } title.Text = "VPN connected"; line.Text = NetStatus.Vpn; }
                else { if (!NetStatus.Hotspot) { Collapse(); return; } title.Text = "Mobile hotspot on"; line.Text = NetStatus.HotspotClients + (NetStatus.HotspotClients == 1 ? " device connected" : " devices connected"); }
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

        // A new lyric line rises a few pixels into place while it fades in (instead of just swapping)
        public static void Glide(TextBlock t, string text)
        {
            if (t.Text == text) return;
            t.Text = text;
            var move = new TranslateTransform(0, 9);
            t.RenderTransform = move;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(9, 0, Motion.T("island", 320)) { EasingFunction = ease });
            t.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, Motion.T("island", 280)) { EasingFunction = ease });
        }
    }

    // ---------------------------------------------------------------- music bars (real spectrum, Spectrum.cs)

    public class Bars : FrameworkElement
    {
        readonly int n;
        readonly double[] shown; // what each bar shows now: eases toward the sound every frame, so motion is fluid
        bool on, fake, waiting; // fake: no sound data (Spectrum off), the picked 4-period bars instead; waiting: music plays but a game is in front (or the widget is covered): checked every 3 s
        TimeSpan every;
        readonly int maxFps; // (its own cap; Settings > Animations "Live animations" 15 / 30 caps it too)
        int ticks, rate;
        public bool OnDesktop; // a desktop widget: also rests while windows cover it

        // fps: how often the bars redraw. Bars inside a see-through glass window (widget, card) cost far more per frame
        // than in the plain menu bar (Windows copies the whole window through the CPU each time), so those use fewer
        public Bars(int count, int fps = 30)
        {
            n = count;
            shown = new double[count];
            maxFps = fps;
            Pace();
            frames.Interval = every;
            frames.Tick += (s, e) => { if (waiting || ++ticks % (rate * 3) == 0) Watch(); if (Step()) InvalidateVisual(); };
            IsVisibleChanged += (s, e) => Watch();
            Loaded += (s, e) => { Media.Changed -= Watch; Media.Changed += Watch; Watch(); };
            Unloaded += (s, e) => { Media.Changed -= Watch; frames.Stop(); if (on) { on = false; Spectrum.Use(false); } };
        }

        readonly DispatcherTimer frames = new DispatcherTimer();

        // Runs (and asks for sound data) only while showing, music plays and no game is in front; afterwards the bars settle
        // flat, then stop
        void Pace() { rate = Math.Min(maxFps, Motion.LiveFps); every = TimeSpan.FromMilliseconds(1000.0 / rate); }

        void Watch()
        {
            Pace();
            if (ArtColors.Get() != usedColors) InvalidateVisual(); // a new song's colours, even while the bars rest
            bool playing = IsVisible && Media.Playing;
            bool want = playing && Motion.On("now_bars") && (Spectrum.Allowed || Motion.Rich("now_bars")) && Spectrum.ScreenIsOn
                && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront() && !Covered();
            bool real = want && Spectrum.Allowed;
            if (real != on) { on = real; Spectrum.Use(on); }
            fake = want && !real;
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
        readonly System.Diagnostics.Stopwatch stepClock = System.Diagnostics.Stopwatch.StartNew(), fakeClock = System.Diagnostics.Stopwatch.StartNew();

        bool Step()
        {
            bool moved = false;
            // eased by the real time since the last step: the timer fires at 31 or 47 ms, not 33 (fixed steps moved unevenly)
            double dt = Math.Min(0.1, stepClock.Elapsed.TotalSeconds);
            stepClock.Restart();
            double scale = dt / every.TotalSeconds, rise = 1 - Math.Pow(0.45, scale), fall = 1 - Math.Pow(0.75, scale);
            for (int i = 0; i < n; i++)
            {
                int a = i * Spectrum.Count / n, b = Math.Max(a + 1, (i + 1) * Spectrum.Count / n);
                double target = 0;
                if (on) { for (int k = a; k < b; k++) target += Spectrum.Bands[k]; target /= b - a; }
                else if (fake) target = Motion.BarLevel(i, fakeClock.Elapsed.TotalSeconds);
                double next = shown[i] + (target - shown[i]) * (target > shown[i] ? rise : fall); // quick rise, gentle fall
                if (Math.Abs(next - shown[i]) > 0.004) moved = true;
                shown[i] = next;
            }
            if (!moved && !on && !fake) { if (waiting) frames.Interval = TimeSpan.FromSeconds(3); else frames.Stop(); }
            return moved;
        }

        Color[] usedColors;
        SolidColorBrush[] fills; // each bar's colour: a blend across the two album colours (plain white / dark ink for a grey cover)
        Color usedInk;

        protected override void OnRender(DrawingContext dc)
        {
            Color[] c = ArtColors.Get();
            Color ink = ((SolidColorBrush)Theme.Primary).Color;
            if (fills == null || c != usedColors || (c == null && ink != usedInk))
            {
                // each bar's own brush, faded to the new song's colours (white for a grey cover): a song change glides
                bool first = fills == null;
                if (first) fills = Enumerable.Range(0, n).Select(i => new SolidColorBrush(ink)).ToArray();
                usedColors = c; usedInk = ink;
                for (int i = 0; i < n; i++)
                {
                    Color to = c == null ? ink : ArtColors.Blend(c[0], c[1], n > 1 ? i / (double)(n - 1) : 0);
                    if (first) fills[i].Color = to;
                    else fills[i].BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, Motion.T("island", 600)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
                }
            }
            double w = ActualWidth, h = ActualHeight, gap = Math.Max(1.5, w / n * 0.32), bw = (w - gap * (n - 1)) / n;
            for (int i = 0; i < n; i++)
            {
                double bh = Math.Max(bw, h * (0.15 + 0.85 * Math.Sqrt(Math.Max(0, shown[i])))); // sqrt: quieter parts still visible
                dc.DrawRoundedRectangle(fills[i], null, new Rect(i * (bw + gap), (h - bh) / 2, bw, bh), bw / 2, bw / 2);
            }
        }
    }

    // ---------------------------------------------------------------- lyrics (the player card, the Now Playing widget)

    public static class LyricReel
    {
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

        internal static void Timing(FrameworkElement at)
        {
            POINT p; Native.GetCursorPos(out p);
            var w = Window.GetWindow(at) as GlassWindow;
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
        // Minutes left (0: off)
        public static int MinutesLeft() { return until == null ? 0 : Math.Max(1, (int)Math.Ceiling((until.Value - DateTime.UtcNow).TotalMinutes)); }

        // minutes = 0: off
        public static void Set(int minutes)
        {
            until = minutes > 0 ? DateTime.UtcNow.AddMinutes(minutes) : (DateTime?)null;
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
    }
}
