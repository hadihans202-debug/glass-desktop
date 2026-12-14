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
        readonly Border pill = new Border { Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Padding = new Thickness(10, 0, 11, 0), VerticalAlignment = VerticalAlignment.Top, ClipToBounds = true, RenderTransformOrigin = new Point(0.5, 0.5) };
        readonly Grid stack = new Grid { VerticalAlignment = VerticalAlignment.Center }; // the pill on top of its layers
        readonly Border[] layers = new Border[2];
        readonly Border mini = new Border { Width = PillH, Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Margin = new Thickness(MenuBar.IslandGap, 0, 0, 0), VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed, RenderTransformOrigin = new Point(0.5, 0.5), Opacity = 0 };
        readonly Grid miniFace = new Grid();
        readonly Ring miniRing = new Ring { Width = PillH - 2 * Room, Height = PillH - 2 * Room };
        readonly TextBlock miniGlyph = new TextBlock { FontFamily = Dropdown.Icons, FontSize = 10.5, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        readonly Border miniArt = new Border { Width = PillH - 2 * Room, Height = PillH - 2 * Room, CornerRadius = new CornerRadius((PillH - 2 * Room) / 2), Visibility = Visibility.Collapsed };
        readonly StackPanel row = new StackPanel { Orientation = Orientation.Horizontal, RenderTransform = new TranslateTransform() };
        readonly TextBlock icon = new TextBlock { FontFamily = Dropdown.Icons, FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
        readonly Grid iconBox = new Grid { VerticalAlignment = VerticalAlignment.Center }; // the icon, and a download's progress ring around it
        // The islands' music note (the mock): a beamed double note in outline (Tabler's "music"), drawn in a 24 box shown at 14.5 px
        readonly Viewbox note = new Viewbox { Width = 14.5, Height = 14.5, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed,
            Child = new System.Windows.Shapes.Path { Width = 24, Height = 24, Stretch = Stretch.None, StrokeThickness = 2.4, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round,
                StrokeLineJoin = PenLineJoin.Round, Data = Geometry.Parse("M3,17 a3,3 0 1,0 6,0 a3,3 0 1,0 -6,0 M13,17 a3,3 0 1,0 6,0 a3,3 0 1,0 -6,0 M9,17 V4 H19 V17 M9,8 H19") } };
        const string NoteGlyph = "\u266A"; // (ShowFront draws the note above for this glyph)
        bool songTint; // the islands' song pill in the album's main colour (Settings "Song pill colour", default on; the "album" look always)
        readonly Ellipse dlRing = new Ellipse { Width = Math.Min(17, PillH - 2 * Room), Height = Math.Min(17, PillH - 2 * Room), StrokeThickness = 1.6, Visibility = Visibility.Collapsed, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(-90), IsHitTestVisible = false };
        string dlDone; // the download whose tick has popped
        readonly TextBlock text = new TextBlock { Visibility = Visibility.Collapsed, FontFamily = Theme.Text, FontSize = 12, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 1), TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 230 };
        readonly Bars bars = new Bars(4) { Width = 16, Height = 12, Margin = new Thickness(7, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly Border cover = new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(4.5), VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed }; // the song's album art
        readonly Border progress = new Border { Height = 2, CornerRadius = new CornerRadius(1), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 3), IsHitTestVisible = false };
        readonly ScaleTransform progressScale = new ScaleTransform(0, 1);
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
        static double PillH { get { return MenuBar.PillTall; } }
        static double Room { get { return PillH >= 26 ? 4 : 3; } } // (the owner: nothing touches a pill's top or bottom: 4 px clear, 3 on the compact 24 px pills) // (the islands' height: the mock's pills are all one height; read when the pill is made)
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

        // ---- Live activities v6 (owner, 2026-12-13): every activity but music sits on a near-black island with a 1.5 px ring in its
        // colour, an outer glow and a tint of it in the fill (Settings > Live Activities "Activity style", Glow, Tint)
        readonly Halo halo = new Halo { IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Top };
        readonly SolidColorBrush ringBrush = new SolidColorBrush(Colors.Transparent), miniRingBrush = new SolidColorBrush(Colors.Transparent);
        Color ringTo, miniRingTo;
        bool urgent; // the glow breathes: timer done, battery at 5 % or less, a meeting starting now
        readonly Border badge = new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(3, 0, 3, 0), MinWidth = 12, Height = 12, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 3, 0), Visibility = Visibility.Collapsed, IsHitTestVisible = false };
        readonly StackPanel fan = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed }; // the rest, fanned out from the bubble on hover
        bool timerDone, wasTimer, plugSeen; // the countdown ran out: it stays (shaken once, breathing) until tapped
        DateTime timerEnd = DateTime.MaxValue; // (when the running timer would end: told apart from Stop, which also ends it)
        readonly TranslateTransform shake = new TranslateTransform();
        readonly StackPanel timerKeys = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed, Margin = new Thickness(6, 0, 0, 0) };
        bool bigDigits; // the timer's last 10 s: the digits large
        DateTime chargeUntil, gameUntil, copiedUntil, savedUntil, backUntil, focusUntil;
        string focusText, backTold;
        bool pillHover; // the pointer is on the main pill: the compact song pill shows its title
        // v6 (owner approved all of it): the call's waves, the mic / camera dot at the island's edge
        readonly Waves waves = new Waves { Width = 17, Height = 12, Margin = new Thickness(7, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
        readonly StackPanel privacy = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(5, 0, 0, 0),
                                                       Background = Brushes.Transparent, Visibility = Visibility.Collapsed };
        readonly System.Windows.Shapes.Ellipse micDot = new System.Windows.Shapes.Ellipse { Width = 6, Height = 6, Margin = new Thickness(1, 0, 1, 0) },
                                               camDot = new System.Windows.Shapes.Ellipse { Width = 6, Height = 6, Margin = new Thickness(1, 0, 1, 0) };
        DateTime savingUntil; string savedText, copiedText; bool wasGame, clipHooked;
        int lapsSeen;
        readonly Dictionary<string, DateTime> snoozed = new Dictionary<string, DateTime>(); // meetings snoozed from the card (5 min)

        // Pills of their own beside the Now Bar (the assistant's), placed by the menu bar next to the capsule; in the islands
        // look each visible one is an island too. Shown whether or not the capsule has anything.
        public readonly StackPanel Side = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };

        static readonly string[] Kinds = { "call", "recording", "friday", "music", "scores", "timer", "stopwatch", "game", "focus", "calendar", "charging", "battery", "earbuds", "bluetooth", "rain", "shelf", "download", "copy", "copied", "vpn", "hotspot" };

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
            iconBox.Children.Add(dlRing); iconBox.Children.Add(icon); iconBox.Children.Add(note);
            ((System.Windows.Shapes.Path)note.Child).Stroke = frontTint;
            iconBox.Margin = new Thickness(0); icon.Margin = new Thickness(0); // (the pill's own padding places it: see ShowFront)
            icon.HorizontalAlignment = HorizontalAlignment.Center;
            // a download (Settings > Animations "Downloads"): the arrow bobs while it runs
            Motion.Live("download", () => shownFront == "download" && Downloads.List.Count > 0 && !Downloads.List[0].Finished && pill.IsVisible && Motion.Style("download") == 0, Motion.Bob(icon, "download", 4, 700));
            row.Children.Add(cover); row.Children.Add(iconBox); row.Children.Add(alertTrack); text.RenderTransform = titleSlide; row.Children.Add(text); row.Children.Add(timerKeys); row.Children.Add(waves); row.Children.Add(bars);
            // the timer's Pause and +1 right in the pill (a click on them doesn't open the card)
            Func<string, bool, Action, TextBlock> key = (gl, glyphFont, act) =>
            {
                var k = new TextBlock { Text = gl, FontFamily = glyphFont ? Dropdown.Icons : Theme.Text, FontSize = glyphFont ? 10 : 11, FontWeight = FontWeights.SemiBold, Margin = new Thickness(7, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Hand, Background = Brushes.Transparent };
                k.Foreground = frontTint;
                k.MouseLeftButtonDown += (s, e) => e.Handled = true;
                k.MouseLeftButtonUp += (s, e) => { e.Handled = true; act(); };
                return k;
            };
            timerKeys.Children.Add(key("\uE769", true, () => Countdown.Pause(!Countdown.Paused)));
            timerKeys.Children.Add(key("+1", false, () => Countdown.Add(TimeSpan.FromMinutes(1))));
            stack.RenderTransform = shake;
            var g = new Grid();
            g.Children.Add(row);
            progress.RenderTransform = progressScale;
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
            halo.Height = PillH + 2 * Halo.Max; halo.Margin = new Thickness(-Halo.Max, -Halo.Max, -Halo.Max, -Halo.Max);
            halo.RenderTransformOrigin = new Point(0.5, 0.5); halo.RenderTransform = pillScale; // (bounces with the pill)
            stack.Children.Add(halo);
            stack.Children.Add(pill);
            pill.BorderBrush = fill; pill.BorderThickness = new Thickness(1.5); // (always 1.5: the ring fades in, nothing reflows; at rest it's the fill, see Ring)
            mini.BorderBrush = miniFill; mini.BorderThickness = new Thickness(1.5);
            stack.Height = PillH + 3; // (two 1.5 px slivers: fits the 30 px bar with the pill centred on the islands)
            miniFace.Children.Add(miniRing); miniFace.Children.Add(miniGlyph); miniFace.Children.Add(miniArt);
            badge.Child = new TextBlock { FontFamily = Theme.Text, FontSize = 9, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            badge.Background = new SolidColorBrush(Color.FromRgb(0x3A, 0x3A, 0x3C));
            mini.Child = miniFace;
            mini.Background = miniFill;
            var mt = new TransformGroup(); mt.Children.Add(miniScale); mt.Children.Add(miniMove);
            mini.RenderTransform = mt;
            Panel.SetZIndex(stack, 1); // (the small pill comes out from under the big one)
            miniGlyph.Foreground = miniTint; miniRing.Stroke = miniTint;
            var both = new StackPanel { Orientation = Orientation.Horizontal };
            both.Children.Add(stack); both.Children.Add(mini); both.Children.Add(badge); both.Children.Add(fan); both.Children.Add(privacy);
            privacy.Children.Add(micDot); privacy.Children.Add(camDot);
            micDot.Fill = new SolidColorBrush(KOrange); camDot.Fill = new SolidColorBrush(KGreen);
            ToolTipService.SetInitialShowDelay(privacy, 150);
            Capsule.Child = both;
            Capsule.RenderTransform = Side.RenderTransform = centreMove;
            Restyle();
            pill.MouseLeftButtonUp += (s, e) => { PressPill(false); e.Handled = true; if (DateTime.UtcNow >= alertUntil && !(order.Count > 0 && Tap(order[0]))) Open(order.Count > 0 ? order[0] : null, false); }; // (an alert has no card)
            pill.MouseLeftButtonDown += (s, e) => PressPill(true);
            pill.MouseLeave += (s, e) => PressPill(false);
            mini.MouseLeftButtonUp += (s, e) => { e.Handled = true; if (order.Count > 1) Pick(order[1]); };
            Capsule.MouseWheel += (s, e) => { e.Handled = true; if (order.Count > 0 && order[0] == "music" && !mini.IsMouseOver) WheelVolume(e.Delta); else Wheel(e.Delta); };
            // Rest the mouse on a pill and its card opens (a click keeps it open); moving away closes it
            pill.MouseEnter += (s, e) => { hoverKind = "front"; hoverWait.Stop(); hoverWait.Start(); pillHover = true; if (shownFront == "music") Update(); };
            pill.MouseLeave += (s, e) => { pillHover = false; if (shownFront == "music") Update(); };
            mini.MouseEnter += (s, e) => { hoverKind = "mini"; if (order.Count > 2 && Islands) Fan(true); else { hoverWait.Stop(); hoverWait.Start(); } };
            Capsule.MouseLeave += (s, e) => Fan(false);
            pill.MouseLeave += (s, e) => hoverWait.Stop();
            mini.MouseLeave += (s, e) => hoverWait.Stop();
            hoverWait.Tick += (s, e) =>
            {
                hoverWait.Stop();
                if ((card != null && !card.IsClosing) || dropHint || order.Count == 0 || DateTime.UtcNow < alertUntil) return;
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
                if (Media.Playing && Media.Art != null && Media.Art != lastArt && order.Count > 0 && order[0] == "music" && !songTint) // (a tinted pill glides to the new colour itself)
                {
                    Color[] ac = ArtColors.Get();
                    if (ac != null) { Color f = PillColor(); Moment(Color.FromArgb(f.A, (byte)((ac[0].R + f.R) / 2), (byte)((ac[0].G + f.G) / 2), (byte)((ac[0].B + f.B) / 2))); }
                }
                lastArt = Media.Art;
            };
            Countdown.Changed += () =>
            {
                // ran out (not stopped): "Timer done" stays, shaken once and breathing, until tapped
                bool ranOut = wasTimer && !Countdown.Running && DateTime.UtcNow >= timerEnd.AddSeconds(-1.5);
                wasTimer = Countdown.Running;
                timerEnd = Countdown.Running && !Countdown.Paused ? DateTime.UtcNow + Countdown.Left : DateTime.MaxValue;
                if (Countdown.Running) timerDone = false;
                if (ranOut) { timerDone = true; if (Event("timer")) Shake(); return; }
                if (Countdown.Running && !since.ContainsKey("timer")) Event("timer"); else Update();
            };
            ShareX.RecordingChanged += on =>
            {
                if (on) { savedText = null; savingUntil = DateTime.MinValue; Event("recording"); return; }
                savingUntil = DateTime.UtcNow.AddSeconds(5); // ("Saving…" until ShareX has the file, at most 5 s)
                Update();
            };
            ShareX.RecordingSaved += Saved;
            Motion.Live("island", () => shownFront == "recording" && ShareX.Recording && pill.IsVisible, Motion.Breathe(iconBox, "island", 0.25, 1, 1200)); // (the red dot pulses)
            Motion.Live("battery_charge", () => Islands && shownFront == "charging" && batt != null && batt.IsVisible && pill.IsVisible && Settings.Get("bar_charge_anim", "pulse") != "none", BattLoop);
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
            GameSession.Changed += () =>
            {
                bool start = GameSession.Active && !wasGame;
                if (start || GameSession.BackToPlan == null) backTold = null; // (each game gets its own "Back to")
                wasGame = GameSession.Active;
                if (start) { gameUntil = DateTime.UtcNow.AddSeconds(3); Event("game"); } // ("Game mode" for 3 s as it starts, then out of the way)
                else if (!GameSession.Active && GameSession.BackToPlan != null && GameSession.BackToPlan != backTold) { backTold = GameSession.BackToPlan; backUntil = DateTime.UtcNow.AddSeconds(3); Event("game"); }
                else if (!GameSession.Active && DateTime.UtcNow < GameSession.LastUntil) Event("game");
                else Update();
            };
            Focus.Changed += () =>
            {
                if (!LiveOn("focus")) return;
                if (Focus.Mode != "") { focusText = Focus.Name(Focus.Mode); focusUntil = DateTime.UtcNow.AddSeconds(2); }
                else { int n = Focus.HeldCount; focusText = n > 0 ? n + (n == 1 ? " notification" : " notifications") + " held back" : "Focus off"; focusUntil = DateTime.UtcNow.AddSeconds(n > 0 ? 3 : 2); }
                Event("focus");
            };
            Privacy.Changed += ShowPrivacy;
            // the call's waves: its app's sound and your mic, sampled off the UI thread only while the call shows (paused when hidden or gaming)
            Motion.Live("call_waves", () => shownFront == "call" && Calls.Active && pill.IsVisible,
                Volume.CallMeter(() => Calls.Exe, () => Calls.MicMuted, (them, you) => waves.Set(them, you)));
            plugSeen = Charging() != null; // (already on the charger when Glass starts: no "Charging" pop)
            Calls.Start(); Copies.Start(); NetStatus.Start(); Earbuds.Start(); Scores.Start(); GameSession.Start();
            Motion.Live("island", () => urgent && pill.IsVisible && halo.Size > 0, Motion.Breathe(halo, "island", 0.35, 1, 1600));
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
            Color? tone = songTint && shownFront == "music" ? AlbumTone(ArtColors.Toned(MenuBar.Look == "light"), MenuBar.Look == "light") : null; // (glides ~400 ms on a new song)
            // v6: an activity (not the song) on the near-black island, ringed, glowing and tinted in its colour
            string style = Settings.Get("live_style", "glow_tint");
            bool glowOn = style == "glow_tint" || style == "glow", tintOn = style == "glow_tint" || style == "tint";
            double tintK = Math.Max(0, Math.Min(45, LiveNum("live_tint", 20))) / 100, glowPx = Math.Max(0, Math.Min(Halo.Max, LiveNum("live_glow", 14)));
            Color dark = MenuBar.Look == "light" ? c : Color.FromArgb(c.A, 0x0B, 0x0B, 0x0E); // (the light look keeps its white pills under dark text)
            bool act = Islands && Activity(shownFront), miniAct = Islands && Activity(shownMini);
            Color k = act ? KindColour(shownFront) : Colors.Transparent, mk = miniAct ? KindColour(shownMini) : Colors.Transparent;
            Glide(fill, ref fillTo, tone ?? (act ? (tintOn ? Mix(dark, k, tintK, c.A) : dark) : Islands ? c : Washed(c, frontTo))); // (the mock: no wash; a moment's colour still runs on top)
            Glide(miniFill, ref miniFillTo, miniAct ? (tintOn ? Mix(dark, mk, tintK, c.A) : dark) : Washed(c, miniTo));
            Ring(pill, ringBrush, fill, ref ringTo, act && glowOn, k);
            Ring(mini, miniRingBrush, miniFill, ref miniRingTo, miniAct && glowOn, mk);
            // The glow only where the bar keeps its own strip (else windows sit right under it: it would take their clicks), and only
            // as far up and down as the window has room (mostly sideways): it fades out before any edge, never cut flat
            bool strip = MenuBar.ReserveWanted(MenuBar.Style);
            double side = act && glowOn && strip ? glowPx : 0, vert = 0;
            var win = Window.GetWindow(pill);
            if (side > 0 && win != null && pill.IsVisible)
            {
                double top = pill.TranslatePoint(new Point(0, 0), win).Y, below = win.ActualHeight - top - PillH;
                vert = Math.Max(0, Math.Min(side, Math.Min(top, below) - 1));
            }
            halo.Set(k, side, vert, PillH / 2);
            bool want = side > 0 && UrgentNow();
            if (want != urgent) { urgent = want; Motion.Recheck(); }
            Color g = Theme.FillHover.Color; // (the plates: grey, so they read under a black island pill too)
            layerFill.Color = Islands ? g : Color.FromArgb((byte)(c.A * 0.8), c.R, c.G, c.B);
        }

        // Settings "Song pill icon" (islands): cover = the round cover, the title, the equaliser on the right (default; the older
        // "art" too), eq = the equaliser in the cover's place, note = the green note and the title
        internal static string SongIcon() { return SongIcon(Settings.Get("island_song_icon", "")); }
        static string SongIcon(string v) { return v == "eq" || v == "note" ? v : "cover"; }
        internal static string SongIconCheck()
        {
            bool ok = SongIcon("") == "cover" && SongIcon("art") == "cover" && SongIcon("cover") == "cover" && SongIcon("eq") == "eq" && SongIcon("note") == "note" && SongIcon("x") == "cover";
            return (ok ? "PASS" : "FAIL") + " song pill icon setting (cover + equaliser by default; the older art value too)";
        }

        // The song pill's tint: the album's main colour darkened until the islands' soft white text reads on it (4.5:1), or on the
        // "light" look a pale wash of it under dark text; null for no colours (a grey or missing cover: the charcoal)
        internal static Color? AlbumTone(Color[] ac, bool light)
        {
            if (ac == null) return null;
            Color a = ac[0], c = a;
            if (light)
                for (double k = 0.35; k >= 0 && ArtColors.Lum(c = Mix(Colors.White, a, k)) < 0.55; k -= 0.05) { }
            else
                for (double k = 0.55; k >= 0.1 && ArtColors.Lum(c = Color.FromRgb((byte)(a.R * k), (byte)(a.G * k), (byte)(a.B * k))) > 0.09; k -= 0.05) { }
            return c;
        }
        static Color Mix(Color a, Color b, double k) { return Color.FromRgb((byte)(a.R + (b.R - a.R) * k), (byte)(a.G + (b.G - a.G) * k), (byte)(a.B + (b.B - a.B) * k)); }
        static Color Mix(Color a, Color b, double k, byte alpha) { Color m = Mix(a, b, k); m.A = alpha; return m; }

        // An activity in the v6 look: everything but the song, the idle date / weather, a level alert and the drop hint
        static bool Activity(string kind) { return kind != null && kind != "music" && kind != "idle" && kind != "alert" && kind != "drop"; }

        // The urgent states, where the glow breathes (a still glow everywhere else)
        bool UrgentNow()
        {
            if (shownFront == "timer") return timerDone;
            if (shownFront == "battery") { var low = LowBattery(); return low != null && low.Item1 <= 5; }
            if (shownFront == "calendar") { var m = Meeting(); return m != null && m.Start <= DateTime.Now && DateTime.Now < m.Start.AddSeconds(30); } // ("Now": a breath at the start)
            return false;
        }

        // v6 colours (owner's list). Light mode takes a deeper shade of each, so it reads on the pale pills.
        static Color Rgb(int hex) { return Color.FromRgb((byte)(hex >> 16), (byte)(hex >> 8), (byte)hex); }
        static readonly Color KGreen = Rgb(0x30D158), KRed = Rgb(0xFF453A), KBlue = Rgb(0x0A84FF), KCyan = Rgb(0x64D2FF), KYellow = Rgb(0xFFD60A), KRose = Rgb(0xFF375F),
                              KPink = Rgb(0xFF2D55), KGrey = Rgb(0x8E8E93), KIndigo = Rgb(0x5E5CE6), KLilac = Rgb(0x7D7AFF), KTeal = Rgb(0x40C8E0), KOrange = Rgb(0xFF9F0A),
                              KPurple = Rgb(0xBF5AF2);
        internal static Color KindColour(string kind)
        {
            switch (kind)
            {
                case "call": case "charging": case "hotspot": return Deep(KGreen);
                case "timer": return Current != null && Current.timerDone ? Deep(KRed) : Deep(TimerColour(Countdown.Running ? Countdown.Left.TotalSeconds : 999));
                case "recording": return Deep(KRed);
                case "download": case "copy": case "bluetooth": case "earbuds": case "vpn": return Deep(KBlue);
                case "stopwatch": return Deep(KCyan);
                case "battery": { var low = LowBattery(); return Deep(low != null && low.Item1 <= 10 ? KRed : KYellow); }
                case "calendar": return Deep(KRose);
                case "game": return Deep(KPink);
                case "copied": return Deep(KGrey);
                case "focus": return Deep(KIndigo);
                case "friday": return Deep(KPurple);
                case "shelf": return Deep(KLilac);
                case "rain": case "scores": return Deep(KTeal);
            }
            return ((SolidColorBrush)Theme.Primary).Color;
        }
        static Color Deep(Color c) { return Theme.Light ? Color.FromRgb((byte)(c.R * 0.8), (byte)(c.G * 0.8), (byte)(c.B * 0.8)) : c; }

        // The timer's colour: orange, turning red through its last minute
        internal static Color TimerColour(double secondsLeft)
        {
            double k = secondsLeft >= 60 ? 0 : secondsLeft <= 0 ? 1 : (60 - secondsLeft) / 60;
            return Mix(KOrange, KRed, k);
        }

        // ---- the order: Settings > Live Activities "Priority" (live_order), the owner's default below; the song (not in the
        // owner's list) sits under the timer while it plays and at the end while paused; the older extras after the list
        internal static readonly string[] DefaultPriority = { "call", "timer_done", "recording", "friday", "meeting", "battery", "timer", "music", "download", "lap", "charging", "bluetooth", "focus", "game", "copied" };
        internal static List<string> Priority()
        {
            var list = (Settings.Get("live_order", "") ?? "").Split(',').Select(x => x.Trim()).Where(x => DefaultPriority.Contains(x)).Distinct().ToList();
            foreach (string k in DefaultPriority) if (!list.Contains(k)) list.Add(k);
            return list;
        }
        // An activity's name in that list
        string PriorityKey(string kind) { return PriorityKey(kind, timerDone, Media.Playing); }
        internal static string PriorityKey(string kind, bool timerDone, bool playing)
        {
            switch (kind)
            {
                case "timer": return timerDone ? "timer_done" : "timer";
                case "stopwatch": return "lap";
                case "calendar": return "meeting";
                case "earbuds": return "bluetooth";
                case "copy": return "download";
                case "music": return playing ? "music" : null;
                default: return kind;
            }
        }
        // Ranked by the list, then the newest first; the rest (not in the list) after it, in Kinds order
        internal static List<string> Rank(IEnumerable<string> on, IList<string> priority, Func<string, string> key, Func<string, DateTime> since)
        {
            Func<string, int> at = k => { string p = key(k); int i = p == null ? -1 : priority.IndexOf(p); return i < 0 ? priority.Count + Array.IndexOf(Kinds, k) : i; };
            return on.OrderBy(at).ThenByDescending(since).ToList();
        }
        // Two on: the first keeps the big pill, the second is the bubble; more: the bubble says "+N" for the rest
        internal static int Extra(int count) { return Math.Max(0, count - 2); }

        internal static string PriorityCheck()
        {
            var pr = DefaultPriority.ToList();
            var t0 = new DateTime(2026, 1, 1);
            var when = new Dictionary<string, DateTime> { { "download", t0 }, { "timer", t0.AddMinutes(1) }, { "call", t0 }, { "copied", t0.AddMinutes(5) }, { "rain", t0.AddMinutes(9) }, { "music", t0 } };
            Func<string, string> key = k => k == "music" ? "music" : k;
            var r = Rank(new[] { "copied", "rain", "download", "timer", "call", "music" }, pr, key, k => when[k]);
            bool ok = string.Join(",", r) == "call,timer,music,download,copied,rain";
            // the timer done jumps above a recording; a paused song sinks below everything in the list
            var r2 = Rank(new[] { "recording", "timer", "music" }, pr, k => PriorityKey(k, true, false), k => t0);
            ok &= string.Join(",", r2) == "timer,recording,music";
            // the real mapping: a running timer under a meeting, the stopwatch as "lap", earbuds as Bluetooth, a playing song above downloads
            var r4 = Rank(new[] { "stopwatch", "earbuds", "download", "music", "timer", "calendar" }, pr, k => PriorityKey(k, false, true), k => t0);
            ok &= string.Join(",", r4) == "calendar,timer,music,download,stopwatch,earbuds";
            // the same rank: the newest first
            var r3 = Rank(new[] { "download", "copy" }, pr, k => "download", k => k == "copy" ? t0.AddSeconds(1) : t0);
            ok &= string.Join(",", r3) == "copy,download";
            ok &= Extra(1) == 0 && Extra(2) == 0 && Extra(3) == 1 && Extra(6) == 4;
            // the timer's colour: orange until the last minute, then towards red, all red at zero
            Color a = TimerColour(300), b = TimerColour(60), m = TimerColour(30), z = TimerColour(0);
            ok &= a == Color.FromRgb(0xFF, 0x9F, 0x0A) && b == a && z == Color.FromRgb(0xFF, 0x45, 0x3A) && m.G < a.G && m.G > z.G && TimerColour(-5) == z;
            double last = 999; for (int sec = 60; sec >= 0; sec -= 5) { double g = TimerColour(sec).G; ok &= g <= last; last = g; }
            return (ok ? "PASS" : "FAIL") + " live activities order (priority list, newest first, timer done first, +N bubble) and the timer's colour ramp";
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
        static readonly Color NoteGreen = Color.FromRgb(0x30, 0xD1, 0x58), NoteGreenDeep = Color.FromRgb(0x24, 0x8A, 0x3D); // (deep: on the white pills)
        Color PillColor() { return Islands ? MenuBar.SongColour() : Theme.FillHover.Color; } // (islands: the same charcoal as the bar's other pills)

        // What the islands window is cut to: the pill, the small pill and the plates showing (the plates' full shapes:
        // the pill covers all but their slivers)
        public List<FrameworkElement> IslandParts()
        {
            var parts = new List<FrameworkElement>();
            if (Side.Visibility == Visibility.Visible) foreach (FrameworkElement e in Side.Children) if (e.Visibility == Visibility.Visible) parts.Add(e);
            if (Capsule.Visibility != Visibility.Visible) return parts;
            if (halo.Visibility == Visibility.Visible && halo.Size > 0) parts.Add(halo); // (the glow round the pill: the window is cut to it too)
            parts.Add(pill);
            if (mini.Visibility == Visibility.Visible) parts.Add(mini);
            if (badge.Visibility == Visibility.Visible && badge.Opacity > 0) parts.Add(badge);
            if (fan.Visibility == Visibility.Visible) foreach (FrameworkElement f in fan.Children) parts.Add(f);
            if (privacy.Visibility == Visibility.Visible) parts.Add(privacy);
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

        // Settings' Glow / Tint sliders: the island follows while you drag; saved once the slider rests (not on every step)
        static readonly Dictionary<string, double> dragging = new Dictionary<string, double>();
        static DispatcherTimer saveDrag;
        internal static double LiveNum(string key, double def) { double v; return dragging.TryGetValue(key, out v) ? v : Settings.Num(key, def); }
        public static void Preview(string key, double v)
        {
            dragging[key] = v;
            if (saveDrag == null)
            {
                saveDrag = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(600) };
                saveDrag.Tick += (s, e) => { saveDrag.Stop(); foreach (var kv in dragging) Settings.Set(kv.Key, kv.Value); dragging.Clear(); };
            }
            saveDrag.Stop(); saveDrag.Start();
            if (Current != null) Current.Restyle();
        }

        // v6: each activity has its own switch (live_<kind>); unset, it follows its older shared one (live_timer for the stopwatch...)
        public static bool LiveOn(string kind) { return Settings.On("live_" + kind, Settings.On("live_" + LiveGroup(kind), true)); }

        // Settings > Live Activities "Priority": one step up (-1) or down (+1)
        public static void MovePriority(string key, int step)
        {
            List<string> l = Priority();
            int i = l.IndexOf(key), j = i + step;
            if (i < 0 || j < 0 || j >= l.Count) return;
            l[i] = l[j]; l[j] = key;
            Settings.Set("live_order", string.Join(",", l));
            if (Current != null) Current.Update();
        }
        public static string PriorityName(string key)
        {
            switch (key)
            {
                case "call": return "Calls";
                case "timer_done": return "Timer done";
                case "recording": return "Screen recording";
                case "friday": return "FRIDAY";
                case "meeting": return "Meeting soon";
                case "battery": return "Low battery";
                case "timer": return "Timer";
                case "music": return "Music (while playing)";
                case "download": return "Downloads";
                case "lap": return "Stopwatch";
                case "charging": return "Charging";
                case "bluetooth": return "Bluetooth";
                case "game": return "Game mode";
                case "copied": return "Copied";
                case "focus": return "Focus";
            }
            return key;
        }

        bool Active(string kind)
        {
            if (kind != "shelf" && !LiveOn(kind)) return false;
            switch (kind)
            {
                case "music": return Media.Has;
                case "timer": return Countdown.Running || timerDone;
                case "charging": return Charging() != null && DateTime.UtcNow < chargeUntil; // (plugging in: shown 4 s, then tucked away)
                case "recording": return ShareX.Recording || DateTime.UtcNow < savingUntil || DateTime.UtcNow < savedUntil;
                case "copied": return DateTime.UtcNow < copiedUntil;
                case "shelf":
                    if (Shelf.Count > 0) Shelf.RemoveAll(f => { DateTime t; return shelvedAt.TryGetValue(f, out t) && DateTime.UtcNow - t > TimeSpan.FromDays(1); });
                    if (shelvedAt.Count > Shelf.Count) foreach (string f in shelvedAt.Keys.ToList()) if (!Shelf.Contains(f, StringComparer.OrdinalIgnoreCase)) shelvedAt.Remove(f); // (files that left the shelf)
                    return Shelf.Count > 0;
                case "calendar": { var m = Meeting(); DateTime z; return m != null && !(snoozed.TryGetValue(m.Uid + m.Start.Ticks, out z) && DateTime.Now < z); }
                case "bluetooth": return DateTime.UtcNow < btUntil;
                case "rain": return DateTime.UtcNow < rainUntil;
                case "download": return Downloads.List.Count > 0;
                case "call": return Calls.Active;
                case "copy": return Copies.Active;
                case "stopwatch": return LapWatch.Running;
                case "scores": return Scores.Active;
                case "game": return GameSession.Active && DateTime.UtcNow < gameUntil || DateTime.UtcNow < backUntil || DateTime.UtcNow < GameSession.LastUntil;
                case "focus": return DateTime.UtcNow < focusUntil;
                case "friday": return FridayNow() != null;
                case "earbuds": return Earbuds.Connected && Earbuds.Level >= 0;
                case "battery": return LowBattery() != null;
                case "vpn": return NetStatus.Vpn != null;
                case "hotspot": return NetStatus.Hotspot;
            }
            return false;
        }

        // Test pictures (MenuBar.Picture, IslandShots): off screen no animation ticks, so the grow-in and fades are settled first
        internal void SettleForPicture()
        {
            foreach (var sc in new[] { pillScale, miniScale })
            {
                sc.BeginAnimation(ScaleTransform.ScaleXProperty, null); sc.BeginAnimation(ScaleTransform.ScaleYProperty, null);
                sc.ScaleX = sc.ScaleY = 1;
            }
            Capsule.BeginAnimation(UIElement.OpacityProperty, null); Capsule.Opacity = 1;
        }

        // The island's off-screen pictures (IslandShots, with Media.Pretend): a low battery and a meeting to show; never set in use
        internal static Tuple<int, TimeSpan?> PretendLow;
        internal static Calendar.Event PretendMeeting;
        internal static Calendar.Event Meeting() { return Media.Pretend ? PretendMeeting : Calendar.Next; }

        // Battery low on battery power: (percent, time left or null)
        static Tuple<int, TimeSpan?> LowBattery()
        {
            if (Media.Pretend) return PretendLow;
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
            if ((DateTime.UtcNow - chargeRead).TotalSeconds < 5) return chargeInfo; // (plugging in shows within 5 s)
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
            if (kind != "shelf" && !LiveOn(kind)) { Update(); return false; }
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
        internal bool KeepActivityForHud { get { return CardOpen || dropHint || order.Count > 0 || (Media.Has && Media.Playing) || Countdown.Running; } }
        internal bool HudAlertActive { get { return DateTime.UtcNow < alertUntil; } }

        internal void EndHudAlert()
        {
            if (alertUntil <= DateTime.UtcNow) return;
            alertUntil = DateTime.MinValue;
            Update();
        }

        public void Nudge() { if (Capsule.Visibility == Visibility.Visible && !pulsing && !hiding) Bounce(pillScale, 1.06); }

        // A system alert in the island (Hud.cs): glyph, label, level 0..1 (-1: none), red = the mic went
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
            return Rank(Kinds.Where(k => since.ContainsKey(k)), Priority(), PriorityKey, k => since[k]);
        }

        // A device just connected (Bluetooth.Watch): its name and battery for a few seconds
        public void Connected(string name, int level)
        {
            btName = name; btLevel = level; btUntil = DateTime.UtcNow.AddSeconds(5);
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
            Calendar.Event meeting = Meeting();
            string ck = meeting != null ? meeting.Uid + meeting.Start.Ticks + (meeting.Start <= DateTime.Now ? "+" : "") : null;
            if (ck != calShown) { calShown = ck; if (ck != null) { if (Event("calendar")) Moment(Islands ? KindColour("calendar") : Blue); return; } }
            DateTime now = DateTime.UtcNow;
            bool plugged = Charging() != null;
            if (plugged && !plugSeen) chargeUntil = now.AddSeconds(4);
            plugSeen = plugged;
            ShowPrivacy();
            if (!clipHooked && MenuBar.Current != null && MenuBar.Current.Handle != IntPtr.Zero) { clipHooked = true; HookClipboard(MenuBar.Current.Handle); }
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
            if (dropHint) { ShowFront("drop", "\uE7B8", "Drop to keep on the shelf", -1, false); ShowRest(new List<string>()); return; }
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
                    // The islands' song pill: tinted with the album's main colour (unless "Song pill colour" is Charcoal; the "album" look
                    // always); the round cover, the title and the equaliser in the album's colours ("Song pill details" Full, or the
                    // "album" look: the artist and a progress line too). No cover: the green note, and the equaliser in green.
                    bool coloured = Islands && ArtColors.Toned(MenuBar.Look == "light") != null;
                    songTint = coloured && (MenuBar.Look == "album" || Settings.Get("island_song_colour", "album") != "charcoal");
                    if (Islands && (MenuBar.Look == "album" || Settings.Get("island_song_details", "simple") == "full"))
                    {
                        string song = Short(Media.Title ?? "", 24);
                        ShowFront(front, NoteGlyph, song + (string.IsNullOrEmpty(Media.Artist) ? "" : "  " + Short(Media.Artist, 18)), frac, true, song, true);
                        break;
                    }
                    // Simple (default): compact, the cover and the equaliser; the title opens out for ~3 s when a new song starts
                    // (peeking), and while the pointer is on the pill (or its card is open)
                    bool open = peeking || pillHover || (card != null && !card.IsClosing);
                    // one line, "Title · Artist" (two lines can't keep 4 px clear in a 28 px pill), trimmed with "…" (text MaxWidth)
                    string title = open ? Short(Media.Title ?? "", 28) : "", two = open && !string.IsNullOrEmpty(Media.Artist) ? title + "  \u00B7  " + Short(Media.Artist, 24) : title;
                    if (Islands && SongIcon() == "cover")
                    {
                        ShowFront(front, NoteGlyph, two, -1, true, open ? title : null);
                        break;
                    }
                    if (Islands) // "eq": the equaliser in the cover's place (the green note with no colours); "note": the green note
                    {
                        bool eq = SongIcon() == "eq" && coloured;
                        ShowFront(front, eq ? "" : NoteGlyph, two, -1, eq, open ? title : null, false, eq);
                        break;
                    }
                    ShowFront(front, Media.Playing ? "\uE8D6" : "\uE769", peeking ? Media.Title + (Media.Artist != null ? "  " + Media.Artist : "") : "", frac, true, peeking ? Media.Title : null); // (idle: just the art and the bars, which lie flat while paused)
                    break;
                case "timer": // a ring drains round the icon, orange turning red through the last minute; the last 10 s in big digits
                    if (timerDone) { ShowFront(front, "\uE916", "Timer done", -1, false); break; }
                    bigDigits = timerEnding;
                    ShowFront(front, "\uE916", (Countdown.Paused ? "Paused  " : "") + Countdown.Text(Countdown.Left), -1, false);
                    Ring(Countdown.Left.TotalSeconds / Math.Max(1, Countdown.Total.TotalSeconds));
                    ((TextBlock)timerKeys.Children[0]).Text = Countdown.Paused ? "\uE768" : "\uE769";
                    break;
                case "charging":
                    var c = Charging();
                    if (c == null) break;
                    ReadWatts();
                    ShowFront(front, "\uE945", c.Item1 + "%" + (c.Item3 != null ? "  ·  " + Charge.Short(c.Item3.Value) + " to " + c.Item2 + "%" : "") + (milliwatts > 500 ? "  ·  " + Math.Round(milliwatts / 1000.0) + " W" : ""), Islands ? -1 : Math.Min(1, c.Item1 / (double)c.Item2), false); // (the islands' battery shows the level: no line too)
                    Batt(c.Item1, true);
                    break;
                case "recording": // ShareX's recording: a pulsing red dot and the time (counted from when Glass saw it start); "Saved · N MB" after
                    if (ShareX.Recording) ShowFront(front, "\u25CF", "Recording  ·  " + Countdown.Text(now - (ShareX.RecordingSince ?? now)), -1, false);
                    else if (now < savingUntil) ShowFront(front, "\uE74E", "Saving\u2026", -1, false);
                    else ShowFront(front, "\uE73E", savedText ?? "Saved", -1, false);
                    break;
                case "copied":
                    ShowFront(front, "\uE8C8", copiedText ?? "Copied", -1, false);
                    break;
                case "focus":
                    ShowFront(front, "\uE708", focusText ?? "Focus", -1, false);
                    break;
                case "shelf":
                    ShowFront(front, "\uE7B8", Shelf.Count + (Shelf.Count == 1 ? " file" : " files"), -1, false);
                    break;
                case "calendar": // 10 min before: a ring drains to the start; then "Now" (one breath)
                    if (meeting == null) break;
                    bool begun = meeting.Start <= DateTime.Now;
                    ShowFront(front, "\uE787", (peeking ? meeting.Title : Short(meeting.Title, 16)) + "  ·  " + (begun ? "Now" : Calendar.When(meeting)), -1, false);
                    if (!begun) Ring(Math.Min(1, (meeting.Start - DateTime.Now).TotalMinutes / 10));
                    break;
                case "bluetooth":
                    ShowFront(front, btName == "Controller" ? "\uE7FC" : "\uE7F6", btName + (btLevel >= 0 ? "  ·  " + btLevel + "%" : ""), -1, false);
                    break;
                case "rain":
                    ShowFront(front, "☔", rainText, -1, false);
                    break;
                case "download": // one: name · % · speed · time left; several running: one combined ring, "3 files"
                    Downloads.Item d = Downloads.List[0];
                    var running = Downloads.List.Where(x => !x.Finished).ToList();
                    string more = Downloads.List.Count > 1 && (d.Finished || running.Count < 2) ? "  +" + (Downloads.List.Count - 1) : "";
                    // the picked look: a ring fills round the arrow (2nd: the line under it), then a green tick pops in
                    bool rich = Motion.Rich("download"), ringed = rich && Motion.Style("download") == 0;
                    double df = d.Frac, speed = d.Speed;
                    TimeSpan? left = d.Left;
                    string what = peeking ? d.Name : Short(d.Name, 18);
                    if (!d.Finished && running.Count > 1)
                    {
                        long total = running.Sum(x => x.Total), done = running.Sum(x => x.Done);
                        df = running.All(x => x.Total > 0) && total > 0 ? done / (double)total : -1;
                        speed = running.Sum(x => x.Speed);
                        left = running.All(x => x.Left != null) ? running.Max(x => x.Left) : null;
                        what = running.Count + " files";
                    }
                    long doneAll = !d.Finished && running.Count > 1 ? running.Sum(x => x.Done) : d.Done;
                    if (d.Finished) ShowFront(front, "\uE73E", "Done  ·  " + (peeking ? d.Name : Short(d.Name, 18)) + more, -1, false);
                    else ShowFront(front, "\uE896", what + "  ·  " + (df >= 0 ? (int)(df * 100) + "%" : doneAll > 0 ? Downloads.Size(doneAll) : d.Source)
                        + (speed > 0 ? "  ·  " + Downloads.Size(speed) + "/s" : "") + (left != null ? "  ·  " + Downloads.Eta(left.Value) : "") + more, ringed ? -1 : df, false);
                    Ring(ringed && !d.Finished ? df : -1);
                    if (d.Finished && rich)
                    {
                        icon.Foreground = new SolidColorBrush(Green);
                        if (dlDone != d.Key) { dlDone = d.Key; Motion.Pop(icon, "download", 0.3, 350); }
                    }
                    Motion.Recheck();
                    break;
                case "call":
                    ShowFront(front, Calls.MicMuted ? "\uEC54" : "\uE717", (peeking ? Calls.App + "  ·  " : Short(Calls.App, 14) + "  ·  ") + Countdown.Text(now - Calls.Since) + (Calls.MicMuted ? "  ·  Muted" : ""), -1, false);
                    break;
                case "friday":
                    { string st = FridayNow(); ShowFront(front, st == "Speaking" ? "\uE767" : st == "Thinking" ? "\uE9F5" : "\uE720", "FRIDAY  \u00B7  " + st, -1, false); }
                    break;
                case "copy":
                    ShowFront(front, "\uE8C8", (Copies.Count > 1 ? "Copying " + Copies.Count + " jobs" : "Copying") + (Copies.Percent >= 0 ? "  ·  " + Copies.Percent + "%" : ""), Copies.Percent / 100.0, false);
                    break;
                case "stopwatch": // the time, the lap, and the last lap against the best (a green or red flash on a new lap)
                    var laps = LapWatch.Laps;
                    string lap = (LapWatch.Paused ? "Paused  " : "") + Countdown.Text(LapWatch.Elapsed) + "  ·  Lap " + (laps.Count + 1);
                    double delta = 0;
                    if (laps.Count >= 2)
                    {
                        delta = (laps[laps.Count - 1] - laps.Take(laps.Count - 1).Min()).TotalSeconds;
                        lap += "  ·  " + (delta <= 0 ? "\u2212" : "+") + Math.Abs(delta).ToString("0.0", CultureInfo.InvariantCulture) + " s";
                    }
                    if (laps.Count != lapsSeen) { if (laps.Count > lapsSeen && laps.Count >= 2) Moment(delta <= 0 ? Green : Red); lapsSeen = laps.Count; }
                    ShowFront(front, "\uE121", lap, -1, false);
                    break;
                case "scores":
                    ShowFront(front, "⚽", Scores.Home + "  " + Scores.HomeScore + " – " + Scores.AwayScore + "  " + Scores.Away + "  ·  " + Scores.Clock, -1, false);
                    break;
                case "game":
                    if (GameSession.Active) { string plan = GameSession.PlanName ?? GameSession.Mode; ShowFront(front, "\uE7FC", "Game mode" + (plan != null ? "  ·  " + plan : ""), -1, false); }
                    else if (now < backUntil) ShowFront(front, "\uE7FC", "Back to " + GameSession.BackToPlan, -1, false);
                    else ShowFront(front, "\uE7FC", "Played " + Charge.Short(GameSession.LastPlayed) + "  ·  " + Short(GameSession.LastName, 16), -1, false);
                    break;
                case "earbuds":
                    ShowFront(front, "\uE7F6", Short(Earbuds.Name, 16) + "  ·  " + Earbuds.Level + "%", Earbuds.Level / 100.0, false);
                    break;
                case "battery":
                    ReadWatts();
                    ShowFront(front, "\uE851", low.Item1 + "%" + (low.Item2 != null ? "  ·  " + Charge.Short(low.Item2.Value) + " left" : "") + (milliwatts < -500 ? "  ·  " + Math.Round(-milliwatts / 1000.0) + " W" : ""), Islands ? -1 : low.Item1 / 100.0, false);
                    Batt(low.Item1, false);
                    break;
                case "vpn":
                    ShowFront(front, "\uE72E", peeking ? "VPN  ·  " + NetStatus.Vpn : "VPN", -1, false);
                    break;
                case "hotspot":
                    ShowFront(front, "\uE88A", "Hotspot" + (NetStatus.HotspotClients > 0 ? "  ·  " + NetStatus.HotspotClients + (NetStatus.HotspotClients == 1 ? " device" : " devices") : ""), -1, false);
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
        // eq: the equaliser in the icon's place (the islands' song pill), no cover
        void ShowFront(string kind, string glyph, string label, double frac, bool music, string bold = null, bool album = false, bool eq = false)
        {
            if (kind != "music") songTint = false;
            // The islands' own ink (MenuBar sets it: dark on the "light" look's white pills, soft white on the others) and album
            // colours toned for the pill, whatever the Windows theme
            bars.LightBg = Islands ? (bool?)(MenuBar.Look == "light") : null;
            Brush ink = Islands ? Theme.BarInk : Theme.Primary;
            if (text.Foreground != ink) text.Foreground = ink;
            if (eq != row.Children.IndexOf(bars) < row.Children.IndexOf(iconBox))
            {
                row.Children.Remove(bars);
                row.Children.Insert(eq ? row.Children.IndexOf(iconBox) : row.Children.Count, bars);
                bars.Margin = new Thickness(eq ? 6 : 7, 0, 0, 0);
            }
            icon.Foreground = frontTint; // (a finished download's tick is green)
            bool drawn = glyph == NoteGlyph;
            note.Visibility = drawn ? Visibility.Visible : Visibility.Collapsed;
            icon.Visibility = drawn ? Visibility.Collapsed : Visibility.Visible;
            if (batt != null && kind != "battery" && kind != "charging") batt.Visibility = Visibility.Collapsed;
            waves.Visibility = kind == "call" ? Visibility.Visible : Visibility.Collapsed;
            if (kind == "call") TextElement.SetForeground(waves, frontTint);
            if (kind != shownFront) Motion.Recheck(); // (the call's waves, the charging pulse: start or stop with what's in front)
            double cs = Islands ? PillH - 2 * Room : 18; // (the islands: a rounded-square cover 4 px clear of the pill's edges (3 compact), the bars 14 px tall)
            if (cover.Width != cs) { cover.Width = cover.Height = cs; bars.Height = Islands ? 14 : 12; }
            cover.CornerRadius = new CornerRadius(Islands ? 5 : 4.5);
            bars.Fallback = Islands && music && Media.Art == null ? (Color?)(MenuBar.Look == "light" ? NoteGreenDeep : NoteGreen) : null; // (no cover: green bars by the note)
            progress.Background = album ? ink : frontTint; // (on the album's colour its own tint wouldn't show)
            if (kind != "download") Ring(-1);
            bool changed = kind != shownFront;
            if (changed && shownFront != null) SlideIn();
            shownFront = kind;
            icon.Text = glyph;
            icon.FontFamily = glyph.Length > 0 && glyph[0] < '\uE000' ? Symbols : Dropdown.Icons; // the icon fonts have no umbrella or ball
            Glide(frontTint, ref frontTo, kind == "music" && glyph == NoteGlyph && (!music || Media.Art == null) ? (Islands && MenuBar.Look == "light" ? NoteGreenDeep : NoteGreen) : album ? ((SolidColorBrush)ink).Color : TintColor(kind)); // (the islands' music note: green)
            Restyle();
            // Music: the album art instead of an icon (when the app gives one)
            bool art = music && Media.Art != null && !eq;
            if (art && shownCover != Media.Art) { shownCover = Media.Art; cover.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill }; }
            cover.Visibility = art ? Visibility.Visible : Visibility.Collapsed;
            iconBox.Visibility = art || eq ? Visibility.Collapsed : Visibility.Visible;
            // Even ends (cc-redesign's audit: the note's ink sat 16.5 from the left end, 12.5 from the right): the left padding
            // takes what's first in from the ink's own inset; measured (cc-redesign, 2x): the cover's and the eq's ink sit 1.5 in, a glyph's ~2.5
            var pad = new Thickness(art || eq ? 11 : 10, 0, 11, 0);
            if (pill.Padding != pad) pill.Padding = pad;
            Visibility track = kind == "alert" && alertLevel >= 0 ? Visibility.Visible : Visibility.Collapsed;
            if (track == Visibility.Visible)
            {
                double w = AlertW * Math.Max(0, Math.Min(1, alertLevel));
                double was = alertMove.X; // (the level: the full-width fill slid left in the rounded track, a transform)
                alertMove.BeginAnimation(TranslateTransform.XProperty, null);
                alertMove.X = w - AlertW;
                if (alertTrack.Visibility == Visibility.Visible) alertMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(was, w - AlertW, Motion.T("island", 120)) { FillBehavior = FillBehavior.Stop });
            }
            Visibility kv = kind == "timer" && !timerDone && Countdown.Running ? Visibility.Visible : Visibility.Collapsed;
            double fs = kind == "timer" && bigDigits ? 15 : 12;
            bigDigits = false;
            if (text.FontSize != fs) { text.FontSize = fs; text.FontWeight = fs > 12 ? FontWeights.SemiBold : FontWeights.Normal; }
            // The song's title opening (hover, a new song) and closing glide with it fading and sliding; closing, it stays in the
            // layout until the pill has narrowed (taken out at once, the pill snapped)
            bool songShut = kind == "music" && !changed && label.Length == 0 && text.Visibility == Visibility.Visible && text.Text.Length > 0;
            bool songOpen = kind == "music" && !changed && label.Length > 0 && (text.Visibility != Visibility.Visible || shutting);
            if (songShut) { if (!shutting) ShutTitle(); }
            else if (songOpen && shutting) { double w = pillClip.Rect.Width; Unshut(); GrowTo(() => Label(label, bold), true, w); }
            else if (text.Text != label || alertTrack.Visibility != track || timerKeys.Visibility != kv) GrowTo(() => { Label(label, bold); alertTrack.Visibility = track; timerKeys.Visibility = kv; }, songOpen);
            bars.Visibility = music && (!album || Islands) ? Visibility.Visible : Visibility.Collapsed;
            bool line = frac >= 0.02 && (!music || album); // (a line just begun was a stray dot)
            progress.Visibility = line ? Visibility.Visible : Visibility.Collapsed;
            // The line stretches inside the measured content and only changes visually with the fraction.
            if (line) progressScale.ScaleX = Math.Min(1, frac);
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
                Brush dim = Theme.Secondary;
                if (Islands) { Color c = ((SolidColorBrush)Theme.BarInk).Color; dim = new SolidColorBrush(Color.FromArgb(150, c.R, c.G, c.B)); } // (the islands' ink, dimmer)
                text.Inlines.Add(new Run(label.Substring(bold.Length)) { Foreground = dim });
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
            if (fanKey != null) Fan(true); // (open: rebuilt when its activities change, closed when fewer than 3 are left)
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
            int extra = Extra(list.Count);
            if (Islands && extra > 0) ((TextBlock)badge.Child).Text = "+" + extra;
            badge.Visibility = Islands && extra > 0 ? Visibility.Visible : Visibility.Collapsed; // (v6: "+N" on the bubble, no plates)
            int n = Islands ? 0 : Math.Min(2, Math.Max(0, list.Count - 2));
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

        ImageSource miniCover;
        void FillMini(string kind)
        {
            bool art = kind == "music" && Media.Art != null;
            if (art && miniCover != Media.Art) { miniCover = Media.Art; miniArt.Background = new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill }; } // (not on every update)
            miniArt.Visibility = art ? Visibility.Visible : Visibility.Collapsed;
            miniGlyph.Visibility = art ? Visibility.Collapsed : Visibility.Visible;
            string g = MiniGlyph(kind);
            miniGlyph.Text = g;
            miniGlyph.FontFamily = g.Length > 0 && g[0] < '\uE000' ? Symbols : Dropdown.Icons;
            Glide(miniTint, ref miniTo, TintColor(kind));
            Restyle();
            miniRing.Frac = MiniFrac(kind);
        }

        // Hovering the bubble with three or more on: all of them fan out as bubbles; a click makes that one the big pill
        string fanKey; // the activities the fan shows (null: closed or closing)
        void Fan(bool open)
        {
            if (open && (order.Count < 3 || !Islands)) open = false;
            GlassWindow.Fade(badge, open ? 0 : 1, 160); // (fanned, every activity shows: no "+N", which crowded the next bubble)
            string key = string.Join(",", order.Skip(2).Take(6));
            if (!open)
            {
                if (fan.Visibility != Visibility.Visible || fanKey == null) return;
                fanKey = null;
                var gone = new DoubleAnimation(0.4, Motion.T("island", 180)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
                var fade = new DoubleAnimation(0, Motion.T("island", 180));
                fade.Completed += (s, e) => { if (fanKey != null) return; fan.Children.Clear(); fan.Visibility = Visibility.Collapsed; Moving(200); };
                foreach (FrameworkElement b in fan.Children) { var sc = (ScaleTransform)b.RenderTransform; sc.BeginAnimation(ScaleTransform.ScaleXProperty, gone); sc.BeginAnimation(ScaleTransform.ScaleYProperty, gone); }
                fan.BeginAnimation(UIElement.OpacityProperty, fade);
                return;
            }
            if (fan.Visibility == Visibility.Visible && key == fanKey) return;
            fanKey = key;
            fan.BeginAnimation(UIElement.OpacityProperty, null); fan.Opacity = 1;
            fan.Children.Clear();
            Color c = PillColor(), dark = MenuBar.Look == "light" ? c : Color.FromArgb(c.A, 0x0B, 0x0B, 0x0E);
            int i = 0;
            foreach (string k in order.Skip(2).Take(6))
            {
                Color kc = KindColour(k);
                var g = MiniGlyph(k);
                var b = new Border { Width = PillH, Height = PillH, CornerRadius = new CornerRadius(PillH / 2), Margin = new Thickness(MenuBar.IslandGap, 0, 0, 0), VerticalAlignment = VerticalAlignment.Top, Cursor = Cursors.Hand,
                    Background = new SolidColorBrush(Mix(dark, kc, 0.2, c.A)), BorderBrush = new SolidColorBrush(kc), BorderThickness = new Thickness(1.5), RenderTransformOrigin = new Point(0.5, 0.5),
                    Child = new TextBlock { Text = g, FontFamily = g.Length > 0 && g[0] < '\uE000' ? Symbols : Dropdown.Icons, FontSize = 10.5, Foreground = new SolidColorBrush(kc), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center } };
                var sc = new ScaleTransform(0.4, 0.4); b.RenderTransform = sc;
                var pop = new DoubleAnimation(0.4, 1, Motion.T("island", 480)) { EasingFunction = new Spring(), BeginTime = TimeSpan.FromMilliseconds(Motion.Ms("island", 40 * i++)) };
                sc.BeginAnimation(ScaleTransform.ScaleXProperty, pop); sc.BeginAnimation(ScaleTransform.ScaleYProperty, pop);
                string kind = k;
                b.MouseLeftButtonUp += (s, e) => { e.Handled = true; Fan(false); Pick(kind); };
                fan.Children.Add(b);
            }
            fan.Visibility = Visibility.Visible;
            Moving(700);
        }

        // A tap that acts instead of opening the card: a finished timer goes away, "Copied" opens the clipboard history, a
        // finished download opens
        bool Tap(string kind)
        {
            if (kind == "timer" && timerDone) { timerDone = false; Update(); return true; }
            if (kind == "copied") { copiedUntil = DateTime.MinValue; Update(); ClipboardHistory(); return true; }
            if (kind == "friday") { Friday.Summon(); return true; } // (her own island)
            if (kind == "download" && Downloads.List.Count == 1 && Downloads.List[0].Finished && Downloads.List[0].Path != null) { Catalog.Open(Downloads.List[0].Path); return true; }
            return false;
        }

        // One shake of the island (the timer ran out)
        void Shake()
        {
            if (!Motion.On("island")) return;
            var a = new DoubleAnimationUsingKeyFrames { Duration = Motion.T("island", 520) };
            double t = 0; foreach (double x in new[] { -5.0, 5, -4, 4, -2, 0 }) a.KeyFrames.Add(new EasingDoubleKeyFrame(x, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(t += Motion.Ms("island", 520) / 6.0))));
            shake.BeginAnimation(TranslateTransform.XProperty, a);
            Moving(560);
        }

        // Battery and charging in the islands: the menu bar's own Segments battery (MenuBar.BatteryIcon), in the activity's colour;
        // made again only when the level or the plug changes
        FrameworkElement batt; int battKey = -1;
        void Batt(int pct, bool charging)
        {
            if (!Islands) { if (batt != null) batt.Visibility = Visibility.Collapsed; return; }
            int key = pct * 2 + (charging ? 1 : 0);
            if (batt == null || key != battKey)
            {
                if (batt != null) iconBox.Children.Remove(batt);
                batt = MenuBar.BatteryIcon(pct, charging, frontTint);
                batt.VerticalAlignment = VerticalAlignment.Center;
                battKey = key;
                iconBox.Children.Add(batt);
                if (battOn) BattLoop(true); // (a new level: the loop moves to the new icon)
            }
            batt.Visibility = Visibility.Visible;
            icon.Visibility = Visibility.Collapsed;
        }

        // Charging in the islands: the bar's own "Charging animation" (Settings > Menu Bar: Pulse / Shimmer / None) on the icon's
        // level, a rested live loop (one cycle, then still; LiveFps, paused when hidden, covered or in a game: Motion.Live)
        bool battOn; Action<bool> battRun;
        void BattLoop(bool on)
        {
            if (battRun != null) battRun(false);
            battRun = null; battOn = on;
            Panel level = on ? Level(batt) : null;
            if (level == null) return;
            if (Settings.Get("bar_charge_anim", "pulse") == "shimmer")
                battRun = Motion.Rested(e => Shimmer(level, e), () => (int)(Motion.Ms("battery_charge", 800) * 1.75), 2200);
            else battRun = Motion.Rested(Motion.Pulse(level, true), () => 2 * Motion.Ms("battery_charge", 800), 3000);
            battRun(true);
        }
        // MenuBar.BatteryIcon: row [bolt] [body Grid: outline, the five bars] [cap]; the bars
        static Panel Level(FrameworkElement icon)
        {
            var row = icon as Panel;
            if (row != null) foreach (UIElement c in row.Children) { var g = c as Grid; if (g != null) foreach (UIElement x in g.Children) if (x is StackPanel) return (Panel)x; }
            return null;
        }
        // The lit segments light up left to right, once
        static void Shimmer(Panel level, bool on)
        {
            foreach (UIElement e in level.Children) e.BeginAnimation(UIElement.OpacityProperty, null);
            if (!on) return;
            double step = Motion.Ms("battery_charge", 800) / 4.0;
            int i = 0;
            foreach (UIElement e in level.Children)
            {
                if (e.Visibility != Visibility.Visible) continue;
                var a = Motion.Capped(new DoubleAnimationUsingKeyFrames { BeginTime = TimeSpan.FromMilliseconds(i++ * step) });
                a.KeyFrames.Add(new LinearDoubleKeyFrame(0.3, TimeSpan.Zero));
                a.KeyFrames.Add(new EasingDoubleKeyFrame(1, TimeSpan.FromMilliseconds(step * 2), new SineEase()));
                e.BeginAnimation(UIElement.OpacityProperty, a);
            }
        }

        // The mic / camera dot at the island's edge (Privacy reads which apps use them): orange = mic, green = camera; hover lists the apps
        void ShowPrivacy()
        {
            bool on = Islands && LiveOn("privacy") && Capsule.Visibility == Visibility.Visible;
            int m = on ? Privacy.MicApps.Count : 0, c = on ? Privacy.CamApps.Count : 0;
            micDot.Visibility = m > 0 ? Visibility.Visible : Visibility.Collapsed;
            camDot.Visibility = c > 0 ? Visibility.Visible : Visibility.Collapsed;
            var lines = new List<string>();
            if (m > 0) lines.Add("Microphone: " + string.Join(", ", Privacy.MicApps));
            if (c > 0) lines.Add("Camera: " + string.Join(", ", Privacy.CamApps));
            privacy.ToolTip = lines.Count > 0 ? string.Join("\n", lines) : null; // (shown, never logged)
            var v = m + c > 0 ? Visibility.Visible : Visibility.Collapsed;
            if (privacy.Visibility != v) { privacy.Visibility = v; Moving(200); }
        }

        // Watts in or out of the battery (Windows' battery report: + charging, - on battery), read off the UI thread every 5 s at most
        static int milliwatts; static DateTime wattsRead; static bool wattsReading;
        static void ReadWatts()
        {
            if (wattsReading || (DateTime.UtcNow - wattsRead).TotalSeconds < 5) return;
            wattsReading = true;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                int mw = 0;
                try { var r = global::Windows.Devices.Power.Battery.AggregateBattery.GetReport(); if (r.ChargeRateInMilliwatts != null) mw = r.ChargeRateInMilliwatts.Value; }
                catch { }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { wattsReading = false; wattsRead = DateTime.UtcNow; bool news = mw != milliwatts; milliwatts = mw; if (news && Current != null) Current.Update(); }));
            });
        }

        // FRIDAY's state from her own island (a part kept out of this repo), read by name so this file builds without it:
        // "Listening", "Thinking" or "Speaking", else null. Her Changed event brings her to the front
        static System.Reflection.MemberInfo fridayEngine; static System.Reflection.PropertyInfo fridayState; static bool fridayLooked;
        object fridayHooked;
        static object FridayEngine()
        {
            if (!fridayLooked)
            {
                fridayLooked = true;
                Type t = typeof(NowBar).Assembly.GetType("Glass.FridayIsland"), i = typeof(NowBar).Assembly.GetType("Glass.IFridayEngine");
                if (t != null && i != null)
                {
                    const System.Reflection.BindingFlags any = System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic;
                    fridayEngine = (System.Reflection.MemberInfo)t.GetProperty("Engine", any) ?? t.GetField("Engine", any);
                    fridayState = i.GetProperty("State");
                }
            }
            if (fridayEngine == null || fridayState == null) return null;
            var p = fridayEngine as System.Reflection.PropertyInfo;
            return p != null ? p.GetValue(null, null) : ((System.Reflection.FieldInfo)fridayEngine).GetValue(null);
        }
        string FridayNow()
        {
            if (!Friday.On) return null;
            object e;
            try { e = FridayEngine(); } catch { return null; }
            if (e == null) return null;
            if (fridayHooked != e) // (her engine is made on the first summon: hooked once it exists)
            {
                fridayHooked = e;
                try
                {
                    var ev = typeof(NowBar).Assembly.GetType("Glass.IFridayEngine").GetEvent("Changed");
                    if (ev != null) ev.AddEventHandler(e, new Action(() => Capsule.Dispatcher.BeginInvoke(new Action(() => { if (FridayNow() != null) Event("friday"); else Update(); }))));
                }
                catch (Exception x) { Log.Write("friday state: " + x.GetType().Name); }
            }
            string st;
            try { st = Convert.ToString(fridayState.GetValue(e, null)); } catch { return null; }
            return st == "Listening" || st == "Thinking" || st == "Speaking" ? st : null;
        }

        // ShareX saved the video (ShareX.LastRecording, about 1.5 s after the stop): "Saved · N MB" for 3 s. Its name is never logged
        void Saved()
        {
            string f = ShareX.LastRecording;
            long len;
            try { if (f == null || !File.Exists(f)) return; len = new FileInfo(f).Length; }
            catch (Exception e) { Log.Write("recording saved: " + e.GetType().Name); return; }
            savingUntil = DateTime.MinValue;
            savedText = "Saved  \u00B7  " + Downloads.Size(len); savedUntil = DateTime.UtcNow.AddSeconds(3); Event("recording");
        }

        // "Copied": the menu bar's own window hears every clipboard change (no window of its own); a short preview for 1.5 s
        [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool AddClipboardFormatListener(IntPtr h);
        void HookClipboard(IntPtr h)
        {
            try
            {
                var src = System.Windows.Interop.HwndSource.FromHwnd(h);
                if (src == null) return;
                src.AddHook((IntPtr w, int msg, IntPtr wp, IntPtr lp, ref bool handled) =>
                {
                    if (msg == 0x031D) Capsule.Dispatcher.BeginInvoke(new Action(Copied), DispatcherPriority.Background); // WM_CLIPBOARDUPDATE
                    return IntPtr.Zero;
                });
                AddClipboardFormatListener(h);
            }
            catch (Exception e) { Log.Write("copied: " + e.GetType().Name); }
        }
        void Copied()
        {
            if (!LiveOn("copied")) return;
            bool text, image, files;
            try
            {
                // password managers mark what they copy: nothing shown (not even that something was copied)
                if (Clipboard.ContainsData("ExcludeClipboardContentFromMonitorProcessing") || Clipboard.ContainsData("Clipboard Viewer Ignore")) return;
                if (Clipboard.ContainsData("CanIncludeInClipboardHistory"))
                {
                    var flag = Clipboard.GetData("CanIncludeInClipboardHistory") as MemoryStream;
                    if (flag == null || flag.Length < 4 || BitConverter.ToInt32(flag.ToArray(), 0) == 0) return;
                }
                text = Clipboard.ContainsText(); image = Clipboard.ContainsImage(); files = Clipboard.ContainsFileDropList();
            }
            catch { return; } // (another app holding the clipboard: nothing shown)
            if (!text && !image && !files) return;
            if (image) { ShowCopied("Image"); return; }
            // the text or the file count on a short-lived thread of its own (a big copy from Excel can take a second)
            var ui = Dispatcher.CurrentDispatcher;
            var read = new System.Threading.Thread(() =>
            {
                string preview = null;
                try
                {
                    if (text)
                    {
                        string t = Clipboard.GetText().Trim();
                        int nl = t.IndexOfAny(new[] { '\r', '\n' });
                        if (nl > 0) t = t.Substring(0, nl);
                        preview = t.Length == 0 ? "Text" : "\u201C" + Short(t, 24) + "\u201D";
                    }
                    else { int n = Clipboard.GetFileDropList().Count; preview = n + (n == 1 ? " file" : " files"); }
                }
                catch { preview = text ? "Text" : null; }
                if (preview != null) ui.BeginInvoke(new Action(() => ShowCopied(preview)));
            }) { IsBackground = true };
            read.SetApartmentState(System.Threading.ApartmentState.STA);
            read.Start();
        }
        void ShowCopied(string preview)
        {
            copiedText = "Copied  \u00B7  " + preview; // (shown only, never logged)
            copiedUntil = DateTime.UtcNow.AddSeconds(1.5);
            Event("copied");
        }
        static void ClipboardHistory() // Win+V
        {
            Native.keybd_event(0x5B, 0, 0, UIntPtr.Zero); Native.keybd_event(0x56, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x56, 0, 2, UIntPtr.Zero); Native.keybd_event(0x5B, 0, 2, UIntPtr.Zero);
        }

        internal DateTime RecordingSince(DateTime fallback) { return ShareX.RecordingSince ?? fallback; }

        // The meeting card's Snooze: out of the island for 5 minutes (only here: nothing is changed in the calendar)
        internal void Snooze(Calendar.Event m) { if (m != null) snoozed[m.Uid + m.Start.Ticks] = DateTime.Now.AddMinutes(5); Update(); }

        // A colour change fades over a moment (a new song, the front switching), never jumps
        static void Glide(SolidColorBrush b, ref Color now, Color to)
        {
            if (now == to) return;
            bool first = now.A == 0;
            now = to;
            if (first) { b.BeginAnimation(SolidColorBrush.ColorProperty, null); b.Color = to; return; }
            b.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, Motion.T("island", 420)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }

        // The ring: in from clear (its own colour, alpha 0) and out to clear, always a glide (Glide snaps in from alpha 0)
        // At rest the 1.5 px ring is painted with the fill's own brush: WPF paints a Border's background inside its border, so a
        // see-through ring left the pill 3 px shorter than PillH (glass-animations measured 21 in 24). Lit, its own brush glides in
        // from the fill's colour; going out it glides back to the fill's colour as it is each frame (the fill may be gliding too), then
        // hands over to the fill again
        static void Ring(Border b, SolidColorBrush ring, SolidColorBrush fillB, ref Color now, bool on, Color k)
        {
            if (on)
            {
                if (b.BorderBrush != ring || b.Tag != null) // (at rest, or lit again mid fade-out: on from the colour it shows now)
                {
                    Color cur = b.BorderBrush == ring ? ring.Color : fillB.Color;
                    b.Tag = null; ring.BeginAnimation(SolidColorBrush.ColorProperty, null); ring.Color = now = cur; b.BorderBrush = ring;
                }
                GlideRing(ring, ref now, k);
            }
            else if (b.BorderBrush == ring && b.Tag == null)
            {
                Color from = ring.Color;
                ring.BeginAnimation(SolidColorBrush.ColorProperty, null); ring.Color = from;
                double ms = Motion.T("island", 320).TotalMilliseconds;
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                TimeSpan? began = null;
                EventHandler frame = null;
                frame = (s, e) =>
                {
                    if (b.Tag != (object)frame) { CompositionTarget.Rendering -= frame; return; } // (lit again: it took over)
                    TimeSpan t0 = ((RenderingEventArgs)e).RenderingTime;
                    if (!began.HasValue) began = t0;
                    double t = ms <= 0 ? 1 : Math.Min(1, (t0 - began.Value).TotalMilliseconds / ms), p = ease.Ease(t);
                    Color f = fillB.Color;
                    ring.Color = Color.FromArgb((byte)(from.A + (f.A - from.A) * p), (byte)(from.R + (f.R - from.R) * p), (byte)(from.G + (f.G - from.G) * p), (byte)(from.B + (f.B - from.B) * p));
                    if (t < 1) return;
                    CompositionTarget.Rendering -= frame;
                    b.Tag = null; b.BorderBrush = fillB;
                };
                b.Tag = frame; now = Colors.Transparent;
                CompositionTarget.Rendering += frame;
            }
        }

        static void GlideRing(SolidColorBrush b, ref Color now, Color to)
        {
            if (now == to || (now.A == 0 && to.A == 0)) return;
            Color from = now.A == 0 ? Color.FromArgb(0, to.R, to.G, to.B) : now;
            if (to.A == 0) to = Color.FromArgb(0, from.R, from.G, from.B);
            now = to;
            b.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(from, to, Motion.T("island", 320)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }

        // Each activity has its own colour on a neutral pill, like the iPhone's (icon, progress line, ring). Dynamic
        // where there's something to take it from: the song's cover, the call app (Discord blurple, WhatsApp green),
        // the game's icon. Light mode takes a deeper shade, so it reads on the pale pill.
        internal static Color TintColor(string kind)
        {
            Color ink = ((SolidColorBrush)Theme.Primary).Color;
            if (Current != null && Current.Islands && Activity(kind)) return KindColour(kind); // (v6: one colour per activity)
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
                case "music": return "\uE8D6";
                case "timer": return "\uE916";
                case "stopwatch": return "\uE121";
                case "charging": return "\uE945";
                case "battery": return "\uE851";
                case "shelf": return "\uE7B8";
                case "calendar": return "\uE787";
                case "bluetooth": case "earbuds": return "\uE7F6";
                case "rain": return "☔";
                case "download": return "\uE896";
                case "copy": return "\uE8C8";
                case "call": return "\uE717";
                case "scores": return "⚽";
                case "game": return "\uE7FC";
                case "vpn": return "\uE72E";
                case "hotspot": return "\uE88A";
                case "recording": return "\u25CF";
                case "copied": return "\uE8C8";
                case "friday": return "\uE720";
                case "focus": return "\uE708";
            }
            return "\uE946";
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

        // Width changes glide. FLIP: laid out once at the wider of the two widths; what shows is a rounded clip
        // gliding from the old width to the new, the content riding its left edge; laid out at the new width when it lands.
        // Per frame only the clips and a transform change: no layout pass
        readonly RectangleGeometry pillClip = new RectangleGeometry { RadiusX = PillH / 2, RadiusY = PillH / 2 };
        readonly TranslateTransform rowMove = new TranslateTransform();
        readonly TranslateTransform centreMove = new TranslateTransform();
        internal double HiddenWidth { get { return pill.Clip == pillClip ? pillClip.Rect.X : 0; } }
        internal void FitLabel(double spare)
        {
            if (pill.Clip != null) return;
            // Reserve the label's margin while compact, before GrowTo measures a new song.
            double current = text.Visibility == Visibility.Visible ? text.ActualWidth : -text.Margin.Left - text.Margin.Right;
            text.MaxWidth = Math.Min(230, Math.Max(0, Math.Floor(current + spare)));
        }
        void ClipWidth(double x, double w)
        {
            // The islands group is centered. Compensate for the hidden left part of its wide layout
            // so the pill and its neighbours arrive exactly where the final layout will place them.
            centreMove.X = Islands ? -x / 2 : 0;
            pillClip.Rect = new Rect(x, 0, w, PillH);
            if (Islands && MenuBar.Current != null) MenuBar.Current.AlignMiddle(x);
            if (halo.Size > 0) halo.Span(x, w);
            for (int i = 0; i < layers.Length; i++) ((RectangleGeometry)layers[i].Clip).Rect = new Rect(x, PillH - 1.5, Math.Max(0, w - 14 * (i + 1)), 1.5);
        }
        int grows;
        // soft: the song's title opening (~280 ms ease-out, the title fading and sliding in); fromW: the width it shows now (-1: its own)
        void GrowTo(Action change, bool soft = false, double fromW = -1)
        {
            double from = fromW > 0 ? fromW : pill.ActualWidth;
            change();
            if (from <= 0 || Capsule.Visibility != Visibility.Visible) return;
            EndGrow(); // (a glide still running lands first)
            pill.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            double to = pill.DesiredSize.Width;
            bool smooth = Motion.Rich("island"); // (the picked look: a smooth 350 ms Standard morph, no overshoot)
            double ms = Motion.T("island", soft ? 280 : smooth ? 350 : 420).TotalMilliseconds;
            if (Math.Abs(to - from) < 0.5 || ms <= 0) return;
            IEasingFunction ease = soft ? new CubicEase { EasingMode = EasingMode.EaseOut } : smooth ? (IEasingFunction)Motion.Standard : new Spring();
            if (soft) TitleFade(true, ms);
            double wide = Math.Max(from, to);
            pill.Width = wide;
            pill.Clip = pillClip;
            pill.Child.RenderTransform = rowMove;
            rowMove.X = wide - from;
            ClipWidth(rowMove.X, from);
            int n = grows;
            TimeSpan? began = null;
            EventHandler frame = null;
            frame = (s, e) =>
            {
                if (n != grows) { CompositionTarget.Rendering -= frame; return; } // (another change took over)
                TimeSpan now = ((RenderingEventArgs)e).RenderingTime;
                if (!began.HasValue) began = now;
                double t = Math.Min(1, (now - began.Value).TotalMilliseconds / ms), w = Math.Max(0, from + (to - from) * ease.Ease(t)), x = wide - w;
                ClipWidth(x, w);
                rowMove.X = x;
                if (t < 1) return;
                CompositionTarget.Rendering -= frame;
                EndGrow();
            };
            CompositionTarget.Rendering += frame;
            Moving((int)ms); // (islands: the window's shape follows)
        }

        // The title fades and slides (6 px) in or out over the glide
        readonly TranslateTransform titleSlide = new TranslateTransform();
        void TitleFade(bool open, double ms)
        {
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var d = TimeSpan.FromMilliseconds(open ? ms : ms * 0.6); // (going, it's gone before the cover reaches it)
            text.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(open ? 0 : 1, open ? 1 : 0, d) { EasingFunction = ease });
            titleSlide.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(open ? -6 : 0, open ? 0 : -6, d) { EasingFunction = ease });
        }

        // The title closing: the pill narrows by the title's width (FLIP clip, its right edge staying put) while the title fades;
        // the cover rides the clip's left edge over where the title was; laid out without it once it lands
        bool shutting;
        readonly TranslateTransform leadMove = new TranslateTransform();
        double TitleWidth { get { return text.ActualWidth + text.Margin.Left + text.Margin.Right; } }
        void ShutTitle()
        {
            double ms = Motion.T("island", 280).TotalMilliseconds;
            double wide = pill.ActualWidth, to = wide - TitleWidth;
            double from = pill.Clip == pillClip ? pillClip.Rect.Width : wide;
            EndGrow();
            if (ms <= 0 || from <= 0 || Capsule.Visibility != Visibility.Visible) { Label("", null); return; }
            shutting = true;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            pill.Width = wide;
            pill.Clip = pillClip;
            leadMove.X = wide - from;
            ClipWidth(leadMove.X, from);
            cover.RenderTransform = leadMove; iconBox.RenderTransform = leadMove;
            if (row.Children.IndexOf(bars) < row.Children.IndexOf(iconBox)) bars.RenderTransform = leadMove; // (Song pill icon = eq: the bars lead, the clip cut them)
            TitleFade(false, ms);
            int n = grows;
            TimeSpan? began = null;
            EventHandler frame = null;
            frame = (s, e) =>
            {
                if (n != grows) { CompositionTarget.Rendering -= frame; return; } // (another change took over: it put things back)
                TimeSpan now = ((RenderingEventArgs)e).RenderingTime;
                if (!began.HasValue) began = now;
                double t = Math.Min(1, (now - began.Value).TotalMilliseconds / ms), w = Math.Max(0, from + (to - from) * ease.Ease(t)), x = wide - w;
                ClipWidth(x, w);
                leadMove.X = x;
                if (t < 1) return;
                CompositionTarget.Rendering -= frame;
                Unshut();
                Label("", null);
                EndGrow();
            };
            CompositionTarget.Rendering += frame;
            Moving((int)ms);
        }

        // Puts back what ShutTitle moved (the title shows again)
        void Unshut()
        {
            if (!shutting) return;
            shutting = false;
            grows++; // (stops its frames)
            cover.RenderTransform = null; iconBox.RenderTransform = null; if (bars.RenderTransform == leadMove) bars.RenderTransform = null; leadMove.X = 0;
            text.BeginAnimation(UIElement.OpacityProperty, null); text.Opacity = 1;
            titleSlide.BeginAnimation(TranslateTransform.XProperty, null); titleSlide.X = 0;
        }

        void EndGrow()
        {
            if (shutting) Unshut(); // (something else changed the pill mid-close: the title's back, the new change lays out from there)
            grows++;
            pill.Width = double.NaN;
            pill.Clip = null;
            rowMove.X = 0;
            centreMove.X = 0;
            halo.Span(0, -1);
            for (int i = 0; i < layers.Length; i++) ((RectangleGeometry)layers[i].Clip).Rect = new Rect(0, PillH - 1.5, 10000, 1.5);
        }

        // Settings > Menu Bar "Size" switched live (Regular <-> Compact): every size taken from the pill's height when the bar was
        // made follows the new one (MenuBar.ApplySize calls it; until then the song pill stayed 26 tall in a 22 px bar)
        public void Resize()
        {
            double h = PillH, inner = h - 2 * Room;
            Fan(false); // (its bubbles are made at the height of the moment)
            EndGrow();
            pill.Height = h; pill.CornerRadius = new CornerRadius(h / 2);
            pillClip.RadiusX = pillClip.RadiusY = h / 2;
            mini.Width = mini.Height = h; mini.CornerRadius = new CornerRadius(h / 2);
            miniRing.Width = miniRing.Height = inner;
            miniArt.Width = miniArt.Height = inner; miniArt.CornerRadius = new CornerRadius(inner / 2);
            dlRing.Width = dlRing.Height = Math.Min(17, inner);
            foreach (var l in layers) { l.Height = h; l.CornerRadius = new CornerRadius(h / 2); }
            EndGrow(); // (the layers' slivers at the new bottom)
            halo.Height = h + 2 * Halo.Max;
            stack.Height = h + 3;
            if (Islands) cover.Width = cover.Height = inner;
            Update();
        }

        // ---------------------------------------------------------- card

        public void CloseCard() { if (card != null) card.Collapse(); }

        // A click: opens the card (or keeps a hover-opened one open); the pill again closes it. hover: opened by resting
        // the mouse on it (it doesn't take the keyboard, and closes when the mouse leaves)
        void Open(string kind, bool hover)
        {
            if (card != null)
            {
                if (card.IsClosing) { card.Reopen(kind, hover); return; }
                if (!hover && card.Hovering) { card.Pin(); return; }
                if (!hover) card.Collapse();
                return;
            }
            if (kind == null || !since.ContainsKey(kind) || kind == "copied" || kind == "focus" || kind == "friday" || (kind == "timer" && timerDone && hover)) return;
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

        // --perf: use the real hover card, including its mouse-away timer, without moving the pointer.
        internal bool OpenMusicHoverForPerf()
        {
            if (card != null || shownFront != "music" || pillHover || peeking) return false;
            Open("music", true);
            Update();
            return card != null && card.Hovering;
        }

        public Rect Rect() { return ScreenRect(pill); }
        internal Rect VisiblePill()
        {
            Rect r = Rect();
            return pill.Clip == pillClip ? new Rect(r.Left + pillClip.Rect.X, r.Top, pillClip.Rect.Width, r.Height) : r;
        }

        internal Rect ReturnPill(string kind)
        {
            if (kind == shownMini && mini.IsVisible) return MiniRect();
            Rect r = Rect();
            if (kind != "music" || shownFront != kind || peeking || pillHover || !Islands ||
                MenuBar.Look == "album" || Settings.Get("island_song_details", "simple") == "full" ||
                text.Visibility != Visibility.Visible || text.ActualWidth <= 0) return r;
            // Land the card directly on the idle cover and equalizer. Keep the visible title's
            // own glide in flight while the card closes, even between the bar's 250 ms ticks.
            double removed = TitleWidth;
            double left = r.Left - centreMove.X + removed / 2;
            if (MenuBar.Current != null) left += MenuBar.Current.MiddleOffset(removed) - MenuBar.Current.MiddleOffset(HiddenWidth);
            if (!shutting) ShutTitle();
            return new Rect(left, r.Top, Math.Max(1, r.Width - removed), r.Height);
        }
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

    // v6: the soft glow round an activity's pill: rounded rings fading outwards, drawn once per change (no blur effect). Laid out
    // Max px bigger than the pill on every side; Size is how far the glow reaches (0: none)
    // The call's waves: two bars for you (the mic), two for them (the call app's sound), each easing to its peak; drawn, not
    // controls. Fed by Volume.CallMeter at the live frame rate while the call shows
    public class Waves : FrameworkElement
    {
        readonly double[] level = new double[4];
        public void Set(float them, float you)
        {
            // (peaks are small: a square root lifts quiet speech; the inner bars a little taller than the outer)
            double t = Math.Sqrt(Math.Max(0, Math.Min(1, them))), y = Math.Sqrt(Math.Max(0, Math.Min(1, you)));
            double[] want = { y * 0.7, y, t, t * 0.7 };
            bool moved = false;
            for (int i = 0; i < 4; i++) { double v = level[i] + (want[i] - level[i]) * 0.5; moved |= Math.Abs(v - level[i]) > 0.01; level[i] = v; }
            if (moved) InvalidateVisual();
        }
        protected override void OnRender(DrawingContext dc)
        {
            var ink = TextElement.GetForeground(this) as SolidColorBrush ?? Brushes.White;
            double w = 2.6, gap = (ActualWidth - 4 * w) / 3, h = ActualHeight;
            for (int i = 0; i < 4; i++)
            {
                double bh = Math.Max(w, h * level[i]);
                dc.DrawRoundedRectangle(ink, null, new Rect(i * (w + gap), (h - bh) / 2, w, bh), w / 2, w / 2);
            }
        }
    }

    public class Halo : FrameworkElement
    {
        public const double Max = 28;
        Color colour; double side, vert, radius, left, width = -1;
        public double Size { get { return side; } }
        // Fade (0-1): the glow comes and goes in ~240 ms instead of popping (its own property: the urgent breath uses Opacity)
        public static readonly DependencyProperty FadeProperty = DependencyProperty.Register("Fade", typeof(double), typeof(Halo),
            new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));
        double Fade { get { return (double)GetValue(FadeProperty); } }
        // side: how far it reaches left and right; vert: up and down (only what the window has room for: never cut flat)
        public void Set(Color c, double side, double vert, double r)
        {
            bool was = this.side > 0, now = side > 0;
            if (now && c == colour && side == this.side && vert == this.vert && r == radius) return;
            if (!now)
            {
                if (!was) return;
                var outA = new DoubleAnimation(0, Motion.T("island", 240));
                outA.Completed += (s, e) => { if (Fade == 0) { this.side = 0; InvalidateVisual(); } }; // (still the old glow while it fades)
                BeginAnimation(FadeProperty, outA);
                return;
            }
            colour = c; this.side = side; this.vert = vert; radius = r;
            if (!was || Fade < 1) BeginAnimation(FadeProperty, new DoubleAnimation(1, Motion.T("island", 240)));
            InvalidateVisual();
        }
        // While the pill's width glides (FLIP), the glow follows its clip: x and width inside the pill (width < 0: the whole pill)
        public void Span(double x, double w) { left = x; width = w; InvalidateVisual(); }

        protected override void OnRender(DrawingContext dc)
        {
            double fade = Fade;
            if (side <= 0 || colour.A == 0 || fade <= 0) return;
            double w = width < 0 ? ActualWidth - 2 * Max : width, h = ActualHeight - 2 * Max;
            if (w <= 0 || h <= 0) return;
            var inner = new Rect(Max + left, Max, w, h);
            Rect outer = inner; outer.Inflate(side, vert);
            // only outside the pill: an outlined (see-through) pill shows no colour blob inside
            dc.PushClip(new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(outer), new RectangleGeometry(inner, radius, radius)));
            int steps = Math.Max(2, (int)Math.Ceiling(side / 2));
            // stacked fills, widest first: the alpha at a fraction t of the way out is about 0.5 * (1 - t)^2, 0 at its edge
            Func<double, double> f = t => 0.5 * Math.Pow(Math.Max(0, 1 - t), 2);
            for (int i = steps; i >= 1; i--)
            {
                double t = i / (double)steps, a = (f((i - 1) / (double)steps) - f(t)) * fade, dx = side * t, dy = vert * t;
                Rect r = inner; r.Inflate(dx, dy);
                var b = new SolidColorBrush(Color.FromArgb((byte)Math.Round(255 * Math.Min(1, a)), colour.R, colour.G, colour.B));
                b.Freeze();
                dc.DrawRoundedRectangle(b, null, r, radius + dx, radius + dy);
            }
            dc.Pop();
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
        bool closed;
        Action menuReturn;
        internal bool IsClosing { get { return closing; } }
        double resumeOpacity, resumeContent;
        readonly Grid content = new Grid();
        readonly DispatcherTimer live = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
        Action refresh = () => { };
        const double W = 360, MaxH = 330, Gap = 10; // W: the widest card (the window is made that wide)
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
            Highlight = kind == "music" ? 0 : Dropdown.Look[2]; // (the music card's colour wash: the glass rim showed as white bits at its corners)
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
                if (closing || closed) return;
                if (!GlassMenu.IsOpen) { Collapse(); return; }
                // Its own right-click menu took the focus: stay open; when that menu closes, take it back (or close if
                // you clicked away into another app)
                if (menuReturn != null) return;
                menuReturn = () =>
                {
                    StopMenuReturn();
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (closing || closed) return;
                        int pid; Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
                        if (pid == Native.Pid) Activate(); else Collapse();
                    }), DispatcherPriority.Input);
                };
                GlassMenu.MenuClosed += menuReturn;
            }), DispatcherPriority.Input);
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Collapse(); };
            MouseWheel += (s, e) => bar.CapsuleWheel(e.Delta);
            live.Tick += (s, e) =>
            {
                refresh();
                Wash(); // (a new song's cover, light / dark mode: only when its colour changes)
                if (clipIPhone != Theme.IPhone && !morphing && content.Clip != null) { PlaceGlassAt(shape, radius, true); ClipContent(clipRect, clipRadius); } // (the iPhone look switched with the card open)
                // The card's content grew or shrank (lyrics arrived, a file left the shelf): reshape to it (checked once a second)
                if (closing || ++liveTicks % 10 != 0) return;
                Rect t = Target();
                if (!morphing && Math.Abs(t.Height - target.Height) > 6) { Fit(t.Bottom); Begin(t, Corner); }
            };
            Closed += (s, e) => { closed = true; StopMenuReturn(); live.Stop(); away.Stop(); CompositionTarget.Rendering -= Frame; };
            IsVisibleChanged += (s, e) => { if (IsVisible && !closing) live.Start(); else live.Stop(); }; // (hidden: nothing ticks)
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

        void StopMenuReturn()
        {
            if (menuReturn == null) return;
            GlassMenu.MenuClosed -= menuReturn;
            menuReturn = null;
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

        internal void Reopen(string kind, bool hover)
        {
            if (!closing || kind != kindShown) return;
            closing = false;
            Hovering = hover;
            outside = 0;
            away.Stop();
            if (hover) away.Start(); else TakeKeyboard();
            live.Start();
            resumeOpacity = Opacity;
            resumeContent = content.Opacity;
            Begin(Target(), Corner, 3);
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
                case "recording": body = RecordingCard(); break;
                case "copy": body = CopyCard(); break;
                case "stopwatch": body = StopwatchCard(); break;
                case "scores": body = ScoresCard(); break;
                case "game": body = GameCard(); break;
                case "earbuds": body = EarbudsCard(); break;
                case "battery": body = ChargeCard(); break;
                case "vpn": case "hotspot": body = NetCard(kind); break;
                case "shelf": body = ShelfCard(); break;
                default: Collapse(); return; // (copied, focus: a tap, not a card)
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
        string washed; // the wash last given to the glass: it changes the glass's shader, so only when it changes
        int liveTicks;
        void Wash()
        {
            if (kindShown == null) return;
            Color[] art = kindShown == "music" ? ArtColors.Get() : null;
            string key = kindShown + "|" + Theme.IPhone + "|" + Theme.Light + "|" + NowBar.TintColor(kindShown) + "|" + (art != null ? art[0].ToString() : "");
            if (key == washed) return;
            washed = key;
            // The music card: the glass itself takes the cover's main colour (the colour wash over it stopped a hair short of
            // the glass's edge: over a bright page the milky glass showed there as a white ring round the card)
            if (art != null)
            {
                Color a = art[0];
                if (Theme.Light) GlassTint(a, 0.3);
                else GlassTint(Color.FromRgb((byte)(a.R * 0.5), (byte)(a.G * 0.5), (byte)(a.B * 0.5)), 0.45);
                return;
            }
            if (!Theme.IPhone) { GlassTint(Colors.Black, 0); return; } // (switched off while open: back to plain glass)
            Color c = NowBar.TintColor(kindShown);
            bool grey = Math.Max(c.R, Math.Max(c.G, c.B)) - Math.Min(c.R, Math.Min(c.G, c.B)) < 40;
            if (Theme.Light) GlassTint(c, grey ? 0 : 0.2);
            else GlassTint(Color.FromRgb((byte)(c.R * 0.5), (byte)(c.G * 0.5), (byte)(c.B * 0.5)), grey ? 0 : 0.45);
        }

        // ---------------------------------------------------------- the morph: one spring for size, place and corners

        // fade: 0 resize, 1 opening, 2 another activity, 3 reverse a close from the current shape and opacity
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
            resumeOpacity = Opacity;
            resumeContent = content.Opacity;
            Rect c = bar.ReturnPill(kindShown);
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
            // When closing, clip the content where it was drawn. Moving it to the destination
            // immediately would flash a displaced copy of the artwork on the first frame.
            if (!closing) content.Margin = new Thickness(target.Left, target.Top, 0, 0);
            ClipContent(new Rect(shape.Left - content.Margin.Left, shape.Top - content.Margin.Top, shape.Width, shape.Height), radius);
            // Content: fades in once the card is half open; out quickly when closing
            if (closing)
            {
                content.Opacity = resumeContent * Math.Max(0, 1 - t * 2.5);
                // The cubic close is already 96% of the way home at two thirds of its duration.
                // Fade the player by distance so an empty second pill never sits over the cover.
                Opacity = resumeOpacity * Math.Min(1, (1 - (kindShown == "music" ? p : t)) * 3);
            }
            else if (fadeMode == 1) content.Opacity = Math.Max(0, Math.Min(1, (t - 0.25) / 0.45));
            else if (fadeMode == 2) content.Opacity = Math.Min(1, t / 0.3);
            else if (fadeMode == 3)
            {
                double blend = Math.Min(1, t / 0.45);
                Opacity = Lerp(resumeOpacity, 1, blend);
                content.Opacity = Lerp(resumeContent, 1, blend);
            }
            if (t < 1) return;
            CompositionTarget.Rendering -= Frame;
            morphing = false;
            if (!closing) Fit(target.Bottom); // a card that shrank: the window follows
            if (closing) Close();
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
        readonly RectangleGeometry morphClip = new RectangleGeometry();

        // The card's content cut to the glass: one RectangleGeometry moved each frame, or with the iPhone look the glass's squircle
        // (GlassOutline), rebuilt only when the rect, the radius or the look changed
        Geometry outline; Rect clipRect; double clipRadius; bool clipIPhone;
        void ClipContent(Rect clip, double r)
        {
            bool iphone = Theme.IPhone;
            if (iphone)
            {
                if (outline == null || !clipIPhone || clip != clipRect || r != clipRadius) outline = GlassOutline(clip, r);
                if (content.Clip != outline) content.Clip = outline;
            }
            else
            {
                if (content.Clip != morphClip) content.Clip = morphClip;
                morphClip.Rect = clip;
                morphClip.RadiusX = morphClip.RadiusY = r;
            }
            clipRect = clip; clipRadius = r; clipIPhone = iphone;
        }

        // The glass's own outline, as Liquid.cs's sdBox draws it: a circular corner, or with the iPhone look a power-4 superellipse
        // on a 1.25x longer corner (back to a circle as the corners meet). The owner saw a cream crescent at each corner of the
        // music card: its colour wash was cut to a 26 px circle, the squircle glass reaches ~3.5 px further into the corner
        public static Geometry GlassOutline(Rect r, double radius)
        {
            if (!Theme.IPhone) { double c = Math.Min(radius, Math.Min(r.Width, r.Height) / 2); var round = new RectangleGeometry(r, c, c); round.Freeze(); return round; } // (one radius on both axes, as the shader: WPF clamps each axis apart)
            double hx = r.Width / 2, hy = r.Height / 2, rr = Math.Min(radius * 1.25, Math.Min(hx, hy));
            double k = 4 - 2 * Math.Max(0, Math.Min(1, (rr / Math.Min(hx, hy) - 0.7) / 0.3));
            var g = new StreamGeometry();
            using (var c = g.Open())
            {
                double[] cx = { r.Right - rr, r.Right - rr, r.Left + rr, r.Left + rr }, cy = { r.Top + rr, r.Bottom - rr, r.Bottom - rr, r.Top + rr };
                for (int q = 0; q < 4; q++)
                    for (int i = 0; i <= 12; i++)
                    {
                        double a = (q * 90 - 90 + 90.0 * i / 12) * Math.PI / 180, ca = Math.Cos(a), sa = Math.Sin(a);
                        var pt = new Point(cx[q] + rr * Math.Sign(ca) * Math.Pow(Math.Abs(ca), 2 / k), cy[q] + rr * Math.Sign(sa) * Math.Pow(Math.Abs(sa), 2 / k));
                        if (q == 0 && i == 0) c.BeginFigure(pt, true, true); else c.LineTo(pt, true, true);
                    }
            }
            g.Freeze();
            return g;
        }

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
            // the album's colours, moving (b31 held them still: the card leaked ~200 MB/min, but that was the endless tint glide, fixed in b32;
            // IslandShots.CardLeak measures the moving eq against a still one)
            var cardBars = new Bars(4, 20) { Width = 18, Height = 16, Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            DockPanel.SetDock(cardBars, System.Windows.Controls.Dock.Right);
            top.Children.Add(cardBars);
            top.Children.Add(names);
            col.Children.Add(top);
            // Seek bar: drag (or click) to a place; the song jumps there when you let go. The fill is a transform: no layout
            var track = new Grid { Height = 14, Background = Brushes.Transparent, Cursor = Cursors.Hand };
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
            // the time played and the time left either side of the bar
            var times = new DockPanel { Margin = new Thickness(0, 14, 0, 2) };
            var at = Dropdown.Text("", 11, Theme.Secondary, false);
            var left = Dropdown.Text("", 11, Theme.Secondary, false);
            at.VerticalAlignment = left.VerticalAlignment = VerticalAlignment.Center;
            at.MinWidth = left.MinWidth = 30; // (the bar doesn't jump as the digits change)
            at.Margin = new Thickness(0, 0, 8, 0); left.Margin = new Thickness(8, 0, 0, 0);
            left.TextAlignment = TextAlignment.Right;
            DockPanel.SetDock(at, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(left, System.Windows.Controls.Dock.Right);
            times.Children.Add(at); times.Children.Add(left); times.Children.Add(track);
            col.Children.Add(times);
            // repeat, shuffle, back | the big white play / pause | next, the sleep timer's moon: three columns, so the play
            // button stays in the middle whichever switches the app offers
            var controls = new Grid { VerticalAlignment = VerticalAlignment.Center };
            controls.ColumnDefinitions.Add(new ColumnDefinition());
            controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            controls.ColumnDefinitions.Add(new ColumnDefinition());
            var leftKeys = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var rightKeys = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Left };
            Grid.SetColumn(rightKeys, 2);
            controls.Children.Add(leftKeys); controls.Children.Add(rightKeys);
            var repeat = Button("\uE8EE", 14, Media.NextRepeat);
            repeat.ToolTip = "Repeat";
            var shuffle = Button("\uE8B1", 14, () => { if (Media.Shuffle != null) Media.SetShuffle(!Media.Shuffle.Value); });
            shuffle.ToolTip = "Shuffle";
            var back = Button("\uE892", 17, Media.Previous);
            foreach (var k in new[] { repeat, shuffle, back }) { k.Width = 34; leftKeys.Children.Add(k); } // (34: six keys fit the 264 px inside)
            var playGlyph = Dropdown.Glyph("\uE768", 18, Brushes.Black);
            var play = new Border { Width = 46, Height = 46, CornerRadius = new CornerRadius(23), Background = Brushes.White, Child = playGlyph, Cursor = Cursors.Hand, Margin = new Thickness(6, 0, 6, 0) };
            play.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { Media.Toggle(); } catch (Exception ex) { Log.Write(ex); } };
            Theme.Pressable(play);
            Grid.SetColumn(play, 1);
            controls.Children.Add(play);
            var next = Button("\uE893", 17, Media.Next);
            next.Width = 34;
            rightKeys.Children.Add(next);
            // Sleep timer: the moon. A tap swaps the controls for the choices in the same row (the card doesn't grow); a
            // choice swaps them back. While it runs, the moon is lit with the minutes left.
            var playRow = new Grid { Margin = new Thickness(0, 2, 0, 0) };
            playRow.Children.Add(controls);
            var choices = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Opacity = 0, Visibility = Visibility.Collapsed };
            var moonGlyph = Dropdown.Glyph("\uE708", 13, Theme.Secondary);
            var moonLeft = Dropdown.Text("", 11, Theme.Secondary, false);
            moonLeft.VerticalAlignment = VerticalAlignment.Center;
            moonLeft.Margin = new Thickness(0, 0, 4, 1);
            var moonRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            moonRow.Children.Add(moonLeft); moonRow.Children.Add(moonGlyph);
            var moon = Theme.Hover(new Border { MinWidth = 34, Height = 36, Padding = new Thickness(6, 0, 6, 0), CornerRadius = new CornerRadius(10), Child = moonRow, Cursor = Cursors.Hand,
                VerticalAlignment = VerticalAlignment.Center, ToolTip = "Sleep timer" }, Brushes.Transparent);
            rightKeys.Children.Add(moon);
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
                TextTrimming = TextTrimming.CharacterEllipsis, Height = LyricRoom, Margin = new Thickness(0, 10, 0, 0), Visibility = Visibility.Collapsed, Background = Brushes.Transparent, TextAlignment = TextAlignment.Center };
            lyric.MouseRightButtonUp += (s, e) => { e.Handled = true; LyricReel.Timing(lyric); };
            col.Children.Add(lyric);
            // No source (nor your folder) has lyrics: said so, with a web search (the browser opens only when pressed) and "Add lyrics…"
            var none = new StackPanel { Margin = new Thickness(0, 12, 0, 0), Visibility = Visibility.Collapsed };
            none.Children.Add(new TextBlock { Text = "No lyrics found", FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, Margin = new Thickness(0, 0, 0, 7), TextAlignment = TextAlignment.Center });
            var noneRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
            noneRow.Children.Add(Pill("Search the web", () =>
            {
                if (Media.Title != null) Catalog.Open("https://www.google.com/search?q=" + Uri.EscapeDataString(((Media.Artist ?? "") + " " + LyricSources.Bare(Media.Title) + " lyrics").Trim()));
            }));
            noneRow.Children.Add(Pill("Add lyrics\u2026", () => { Collapse(); LyricsAdd.Ask(); }));
            ((FrameworkElement)noneRow.Children[0]).Margin = new Thickness(0);
            none.Children.Add(noneRow);
            col.Children.Add(none);
            ImageSource shownArt = null;
            string shownApp = "", shownLine = null;
            Color[] shownColors = null;
            bool colorsRead = false; bool washIPhone = Theme.IPhone; string timesFor = null;
            int lineAt = -2;
            // Under the line: "Not synced" for plain words spread over the song (or the nudge in use), and on hover the nudge itself,
            // kept per song and for any source: -0.5 s (lyrics are early), +0.5 s (late), Reset
            var timing = new DockPanel { Margin = new Thickness(0, 4, 0, 0), Visibility = Visibility.Collapsed, Background = Brushes.Transparent };
            var nudges = new StackPanel { Orientation = Orientation.Horizontal, Opacity = 0 };
            Func<string, string, double, TextBlock> tiny = (label, tip, by) =>
            {
                var t = new TextBlock { Text = label, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, Margin = new Thickness(12, 0, 0, 0), Cursor = Cursors.Hand, ToolTip = tip, Background = Brushes.Transparent };
                t.MouseEnter += (s, e) => t.Foreground = Theme.Primary;
                t.MouseLeave += (s, e) => t.Foreground = Theme.Secondary;
                t.MouseLeftButtonUp += (s, e) => { e.Handled = true; Lyrics.Nudge(by); lineAt = -2; };
                return t;
            };
            nudges.Children.Add(tiny("\u22120.5 s", "Lyrics are early: show them 0.5 s later", -0.5));
            nudges.Children.Add(tiny("+0.5 s", "Lyrics are late: show them 0.5 s sooner", 0.5));
            TextBlock reset = tiny("Reset", "Timing as published", 0);
            nudges.Children.Add(reset);
            DockPanel.SetDock(nudges, System.Windows.Controls.Dock.Right);
            timing.Children.Add(nudges);
            var syncNote = new TextBlock { FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, TextTrimming = TextTrimming.CharacterEllipsis };
            timing.Children.Add(syncNote);
            MouseEventHandler hover = (s, e) => GlassWindow.Fade(nudges, lyric.IsMouseOver || timing.IsMouseOver ? 1 : 0, 160);
            lyric.MouseEnter += hover; lyric.MouseLeave += hover; timing.MouseEnter += hover; timing.MouseLeave += hover;
            col.Children.Insert(col.Children.IndexOf(lyric) + 1, timing);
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
                if (cc != shownColors || !colorsRead || washIPhone != Theme.IPhone)
                {
                    shownColors = cc; colorsRead = true; washIPhone = Theme.IPhone; artWash.Tag = null; // (Tint skips an unchanged colour: the corner changes with the look)
                    ArtColors.Tint(artWash, Theme.IPhone ? 0 : Corner, 1.6); // (iPhone look: the card's squircle clip shapes it, see GlassOutline) // the card's gradient: the cover's two colours (none for a grey cover)
                    Motion.Tint(accent, cc != null ? cc[0] : ((SolidColorBrush)Theme.Accent).Color, "island", 500);
                }
                playGlyph.Text = Media.Playing ? "\uE769" : "\uE768";
                shuffle.Visibility = Media.Shuffle == null ? Visibility.Collapsed : Visibility.Visible; // (the columns keep play centred)
                ((TextBlock)shuffle.Child).Foreground = Media.Shuffle == true ? accent : Theme.Secondary;
                repeat.Visibility = Media.Repeat == null ? Visibility.Collapsed : Visibility.Visible;
                ((TextBlock)repeat.Child).Text = Media.Repeat == global::Windows.Media.MediaPlaybackAutoRepeatMode.Track ? "\uE8ED" : "\uE8EE"; // (this song: the "1" arrows)
                ((TextBlock)repeat.Child).Foreground = Media.Repeat == global::Windows.Media.MediaPlaybackAutoRepeatMode.None || Media.Repeat == null ? Theme.Secondary : accent;
                int sl = SleepTimer.MinutesLeft();
                string st = sl > 0 ? sl + "m" : "";
                if (moonLeft.Text != st) { moonLeft.Text = st; moonGlyph.Foreground = sl > 0 ? Theme.Accent : Theme.Secondary; moonLeft.Foreground = moonGlyph.Foreground; }
                TimeSpan p = Media.Position, d = Media.Duration;
                if (drag >= 0 && d.TotalSeconds > 0) p = TimeSpan.FromSeconds(d.TotalSeconds * drag);
                double frac = d.TotalSeconds > 0 ? Math.Min(1, p.TotalSeconds / d.TotalSeconds) : 0;
                double fx = Math.Round((frac - 1) * rail.ActualWidth); // (whole pixels: it moves about once a second, not on every 100 ms tick: each move repaints the card's glass)
                if (fillMove.X != fx) fillMove.X = fx;
                string widest = "-" + System.Text.RegularExpressions.Regex.Replace(Countdown.Text(d), @"\d", "0"); // (sized for this song's longest time: a 10-minute song's bar didn't jump once)
                if (widest != timesFor)
                {
                    timesFor = widest;
                    var ft = new FormattedText(widest, System.Globalization.CultureInfo.InvariantCulture, FlowDirection.LeftToRight, new Typeface(left.FontFamily, left.FontStyle, left.FontWeight, left.FontStretch), left.FontSize, Brushes.Black, 1.0);
                    at.MinWidth = left.MinWidth = Math.Max(30, Math.Ceiling(ft.Width) + 1);
                }
                at.Text = Countdown.Text(p);
                left.Text = d > TimeSpan.Zero ? "-" + Countdown.Text(d - p) : "";
                // the line being sung (as the Now Playing widget does): a new line rises in, its words light up as it's sung
                List<Lyrics.Line> l = Lyrics.Current;
                Visibility lv = l == null ? Visibility.Collapsed : Visibility.Visible;
                if (lyric.Visibility != lv) lyric.Visibility = lv;
                Visibility nv = l == null && Lyrics.Missing && Settings.On("lyrics", true) ? Visibility.Visible : Visibility.Collapsed;
                if (none.Visibility != nv) none.Visibility = nv;
                if (timing.Visibility != lv) timing.Visibility = lv;
                if (l == null) { lineAt = -2; return; }
                double off = Lyrics.Offset.TotalSeconds;
                string note = l[0].Guessed ? "Not synced \u00B7 timing guessed" : off != 0 ? "Timing " + off.ToString("+0.0;-0.0", CultureInfo.InvariantCulture) + " s" : "";
                if (syncNote.Text != note) syncNote.Text = note;
                Visibility rv = off != 0 ? Visibility.Visible : Visibility.Collapsed;
                if (reset.Visibility != rv) reset.Visibility = rv;
                TimeSpan t = Media.Position + Lyrics.Offset + TimeSpan.FromMilliseconds(250); // a hair early reads better
                int i = Lyrics.At(l, t);
                string text = i >= 0 ? l[i].Text : "";
                if (i != lineAt)
                {
                    lineAt = i;
                    if (text.Length > 0) text = FitLyric(lyric, text, lyric.ActualWidth > 0 ? lyric.ActualWidth : 264);
                    else { lyric.FontSize = 15; lyric.LineHeight = double.NaN; }
                    Glide(lyric, text.Length > 0 ? text : "♪"); // (a note through the intro and instrumental parts)
                    lyric.Tag = null; // (the word-by-word colouring starts over)
                }
                if (text.Length > 0)
                {
                    TimeSpan end = i + 1 < l.Count ? l[i + 1].At : l[i].At + TimeSpan.FromSeconds(5);
                    LyricReel.Words(lyric, text, Lyrics.Frac(l[i], t, end)); // (its word stamps when the LRC has them)
                }
            };
            return col;
        }

        // The sung line fitted to the lyric's two-line room (42 px: the card keeps its height line to line), never cut: 15 px; a long
        // one 13.5 px; longer, 12 px on three tight lines; past that, shortened at a word with "…" (the owner saw a third line cut off)
        internal const double LyricRoom = 42;
        internal static string FitLyric(TextBlock t, string text, double width)
        {
            // measured as a TextBlock like the card's own wraps it (FormattedText kept a long word on one overflowing line; the
            // TextBlock breaks it over three)
            var m = new TextBlock { FontFamily = t.FontFamily, FontStyle = t.FontStyle, FontWeight = FontWeights.Bold, FontStretch = t.FontStretch, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center };
            Func<string, double, double, double> tall = (s, size, line) =>
            {
                m.Text = s; m.FontSize = size; m.LineHeight = line > 0 ? line : double.NaN;
                m.Measure(new Size(Math.Max(1, width), double.PositiveInfinity));
                return m.DesiredSize.Height;
            };
            foreach (var f in new[] { new[] { 15.0, 0 }, new[] { 13.5, 0 }, new[] { 12.0, 14 } })
                if (tall(text, f[0], f[1]) <= LyricRoom) { t.FontSize = f[0]; t.LineHeight = f[1] > 0 ? f[1] : double.NaN; return text; }
            t.FontSize = 12; t.LineHeight = 14;
            string cut = text;
            while (cut.Length > 1 && tall(cut + "\u2026", 12, 14) > LyricRoom)
            {
                int sp = cut.LastIndexOf(' ');
                cut = sp > 0 ? cut.Substring(0, sp).TrimEnd(',', ';', ':', ' ') : cut.Substring(0, cut.Length - 1);
            }
            return cut + "\u2026";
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
            row.Children.Add(Pill("+5 min", () => Countdown.Add(TimeSpan.FromMinutes(5))));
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
            var row = Buttons();
            row.Children.Add(link);
            // low battery: G-Helper's "Max Battery" mode, when it has one and it isn't on already (through ModePicker, like the menu)
            if (kindShown == "battery")
            {
                int active;
                string exe = StatusMenus.PowerTarget(out active);
                foreach (KeyValuePair<string, int> m in StatusMenus.PowerModes())
                    if (m.Key == "Max Battery" && m.Value != active && exe != null && File.Exists(exe))
                    {
                        int slot = m.Value;
                        row.Children.Insert(0, Pill("Max Battery", () => { StatusMenus.SetPowerMode(exe, slot); Collapse(); }, Theme.Accent));
                    }
            }
            col.Children.Add(row);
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
            Calendar.Event ev = NowBar.Meeting();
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
            row.Children.Add(Pill("Snooze 5 min", () => { bar.Snooze(Calendar.Next); Collapse(); }));
            row.Children.Add(Pill("Dismiss", () => { Calendar.Event now = Calendar.Next; if (now != null) Calendar.Dismiss(now); bar.Update(); Collapse(); }));
            col.Children.Add(row);
            refresh = () =>
            {
                Calendar.Event e = NowBar.Meeting();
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

        // ShareX's recording: the time, Stop, its folder (file size, pause and the mic level: ShareX doesn't tell them)
        UIElement RecordingCard()
        {
            var col = new StackPanel();
            col.Children.Add(Dropdown.Text("Screen recording", 14, Theme.Primary, true));
            var big = Big(36);
            col.Children.Add(big);
            var row = Buttons();
            row.Children.Add(Pill("Stop", () => { ShareX.StopRecording(); Collapse(); }, Theme.Accent));
            row.Children.Add(Pill("Open folder", () => { Collapse(); string d = ShareX.OutputFolder(); if (d != null) Catalog.Open(d); }));
            col.Children.Add(row);
            DateTime from = DateTime.UtcNow;
            refresh = () => { big.Text = ShareX.Recording ? Countdown.Text(DateTime.UtcNow - bar.RecordingSince(from)) : "Saved"; };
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
        public bool Still; // drawn settled, never moving (the music card: each frame repainted its glass, which leaked GPU memory)
        // Every bar's colour when there are no album colours (the islands with no cover: green), else null: the ink
        public Color? Fallback { get { return fallback; } set { if (fallback != value) { fallback = value; InvalidateVisual(); } } }
        Color? fallback;
        public bool? LightBg; // on the islands: the album colours toned for their pill (true: the white pills), the bar's ink for a grey cover; null: the theme's
        // The bar's off-screen pictures (Media.Pretend): each bar's height (0..1) instead of the sound, as the mock shows them
        // Setting it redraws every Bars at once: off screen no frame ticks, so a drawing made before it was set would stay flat
        internal static double[] PretendLevels
        {
            get { return pretendLevels; }
            set { pretendLevels = value; foreach (WeakReference w in made) { var b = w.Target as Bars; if (b != null) b.InvalidateVisual(); } }
        }
        static double[] pretendLevels;
        static readonly List<WeakReference> made = new List<WeakReference>(); // (every Bars, for that redraw; UI thread only)
        Color[] Colours() { return LightBg == null ? ArtColors.Get() : ArtColors.Toned(LightBg.Value); }

        // fps: how often the bars redraw. Bars inside a see-through glass window (widget, card) cost far more per frame
        // than in the plain menu bar (Windows copies the whole window through the CPU each time), so those use fewer
        public Bars(int count, int fps = 30)
        {
            n = count;
            shown = new double[count];
            made.RemoveAll(w => !w.IsAlive); made.Add(new WeakReference(this));
            maxFps = fps;
            Pace();
            frames.Interval = Interval;
            frames.Tick += (s, e) => { if (waiting || ++ticks % (rate * 3) == 0) Watch(); if (Step()) InvalidateVisual(); };
            IsVisibleChanged += (s, e) => Watch();
            Loaded += (s, e) => { Media.Changed -= Watch; Media.Changed += Watch; Watch(); };
            Unloaded += (s, e) => { Media.Changed -= Watch; frames.Stop(); if (on) { on = false; Spectrum.Use(false); } };
        }

        readonly DispatcherTimer frames = new DispatcherTimer();

        // Runs (and asks for sound data) only while showing, music plays and no game is in front; afterwards the bars settle
        // flat, then stop
        void Pace() { rate = Math.Min(maxFps, Motion.LiveFps); every = TimeSpan.FromMilliseconds(1000.0 / rate); }
        // The timer's interval: Windows fires timers on its 15.6 ms tick, so asking for 33 ms got 47 (21 fps: the pill's eq read as
        // slow); just under a whole number of ticks gets 31 ms at 30 fps (62.5 at 15)
        TimeSpan Interval { get { return TimeSpan.FromMilliseconds(Math.Max(1, Math.Floor(every.TotalMilliseconds / 15.625)) * 15.625 - 1); } }

        void Watch()
        {
            Pace();
            if (Colours() != usedColors) InvalidateVisual(); // a new song's colours, even while the bars rest
            bool playing = IsVisible && Media.Playing && !Still;
            bool want = playing && Motion.On("now_bars") && (Spectrum.Allowed || Motion.Rich("now_bars")) && Spectrum.ScreenIsOn
                && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront() && !Covered();
            bool real = want && Spectrum.Allowed;
            if (real != on) { on = real; Spectrum.Use(on); }
            fake = want && !real;
            waiting = playing && !want;
            if (want) frames.Interval = Interval;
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
            // the sound comes smoothed already (Spectrum): eased lightly on top, or the beats came out soft; the steady motion eases more
            double scale = dt / every.TotalSeconds, rise = 1 - Math.Pow(on ? 0.2 : 0.45, scale), fall = 1 - Math.Pow(on ? 0.6 : 0.75, scale);
            for (int i = 0; i < n; i++)
            {
                int a = i * Spectrum.Count / n, b = Math.Max(a + 1, (i + 1) * Spectrum.Count / n);
                double target = 0;
                if (on) for (int k = a; k < b; k++) target = Math.Max(target, Spectrum.Bands[k]); // (its loudest band: an average of three barely moved)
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
            Color[] c = Colours();
            Color ink = fallback ?? ((SolidColorBrush)(LightBg == null ? Theme.Primary : Theme.BarInk)).Color;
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
                double lv = Media.Pretend && PretendLevels != null ? PretendLevels[i % PretendLevels.Length] : shown[i];
                double bh = Math.Max(bw, h * (0.15 + 0.85 * (on ? Math.Max(0, lv) : Math.Sqrt(Math.Max(0, lv))))); // the sound: straight (sqrt squeezed its swing near the top); the steady motion: sqrt
                dc.DrawRoundedRectangle(fills[i], null, new Rect(i * (bw + gap), (h - bh) / 2, bw, bh), bw / 2, bw / 2);
            }
        }
    }

    // ---------------------------------------------------------------- lyrics (the player card, the Now Playing widget)

    // "Add lyrics…" (the music card, when none were found): paste the words (or LRC) or pick a .lrc / .txt; saved as
    // "Artist - Title" in your lyrics folder, then the song is looked up again (your folder comes first)
    public class LyricsAdd : GlassWindow
    {
        public static void Ask()
        {
            if (!Media.Has || string.IsNullOrEmpty(Media.Title)) return;
            new LyricsAdd(Media.Title, Media.Artist ?? "").Show();
        }

        LyricsAdd(string title, string artist)
        {
            Topmost = true;
            GlassWidth = 440;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            col.Children.Add(new TextBlock { Text = "Add lyrics", FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary });
            col.Children.Add(new TextBlock { Text = (artist.Length > 0 ? artist + " \u2013 " : "") + title, FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary,
                TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 2, 0, 10) });
            var box = new TextBox { AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, Height = 220, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Primary, CaretBrush = Theme.Primary, Background = Theme.Fill, BorderBrush = Theme.Faint, Padding = new Thickness(8, 5, 8, 6) };
            col.Children.Add(box);
            var hint = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 8, 0, 12), TextWrapping = TextWrapping.Wrap,
                Text = "Paste the words, or LRC with [mm:ss.xx] times. Saved in your lyrics folder (" + LyricSources.Folder() + ")." };
            col.Children.Add(hint);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            buttons.Children.Add(Button("Choose a file\u2026", false, () =>
            {
                var pick = new Microsoft.Win32.OpenFileDialog { Filter = "Lyrics (*.lrc;*.txt)|*.lrc;*.txt", Title = "Lyrics for this song" };
                if (pick.ShowDialog(this) == true) box.Text = File.ReadAllText(pick.FileName);
            }));
            buttons.Children.Add(Button("Cancel", false, Close));
            buttons.Children.Add(Button("Save", true, () =>
            {
                if (box.Text.Trim().Length == 0) { hint.Text = "Paste the lyrics first (or choose a file)."; return; }
                try { LyricSources.Save(title, artist, box.Text); Lyrics.Again(); Close(); }
                catch (Exception e) { Log.Write("lyrics add: " + e.GetType().Name); hint.Text = "Couldn't save there: " + e.Message; } // (the message names the file: on screen only)
            }));
            col.Children.Add(buttons);
            Root.Children.Add(col);
            Loaded += (s, e) => { Native.TakeForeground(Handle); Activate(); Keyboard.Focus(box); SpringIn(0.95); };
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) Close(); };
        }

        static Border Button(string label, bool main, Action run)
        {
            var b = Theme.Hover(new Border { Padding = new Thickness(14, 5, 14, 6), Margin = new Thickness(8, 0, 0, 0), CornerRadius = new CornerRadius(13), Cursor = Cursors.Hand,
                Child = Dropdown.Text(label, 12.5, main ? Brushes.White : Theme.Primary, true) }, main ? Theme.Accent : Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { run(); } catch (Exception ex) { Log.Write("lyrics card: " + ex.GetType().Name); } }; // (never the file or song)
            return b;
        }
    }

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

        // The pair toned for a dark background whatever the theme (the charcoal islands): every hue brought to full brightness,
        // so a dark cover's colours still read. Media.Pretend (the bar's off-screen pictures) gives Pretend instead.
        internal static Color[] Pretend;
        static ImageSource darkFor;
        static bool darkRead, darkLight;
        static Color[] dark;
        // (light: toned for a white pill instead, as Get does in the light theme)
        public static Color[] Toned(bool light)
        {
            if (Media.Pretend) return Pretend;
            if (light == Theme.Light) return Get();
            if (darkRead && Media.Art == darkFor && light == darkLight) return dark;
            darkRead = true; darkFor = Media.Art; darkLight = light; dark = null;
            var b = darkFor as BitmapSource;
            if (b != null && b.PixelWidth > 0)
                try { dark = From(b, light); } catch (Exception e) { Log.Write("album colours: " + e.Message); }
            return dark;
        }

        // Dark and grey covers: a navy cover gives colours that read on the islands' charcoal (3:1 or more), a grey one none
        internal static string DarkCheck()
        {
            Func<byte, byte, byte, BitmapSource> plain = (r, g, b) =>
            {
                var px = new byte[24 * 24 * 4];
                for (int i = 0; i < px.Length; i += 4) { px[i] = b; px[i + 1] = g; px[i + 2] = r; px[i + 3] = 255; }
                return BitmapSource.Create(24, 24, 96, 96, PixelFormats.Bgra32, null, px, 24 * 4);
            };
            Func<Color, double> lum = c => 0.2126 * Lin(c.R) + 0.7152 * Lin(c.G) + 0.0722 * Lin(c.B);
            double bg = lum(Color.FromRgb(0x1C, 0x1C, 0x1E));
            Color[] navy = From(plain(0x10, 0x1C, 0x50), false), maroon = From(plain(0x40, 0x08, 0x10), false);
            bool ok = navy != null && maroon != null && navy.Concat(maroon).All(c => (lum(c) + 0.05) / (bg + 0.05) >= 3) && From(plain(0x30, 0x30, 0x30), false) == null;
            // and on the "light" look's white pills: the deeper tones
            ok &= From(plain(0x10, 0x1C, 0x50), true).Concat(From(plain(0x40, 0x08, 0x10), true)).All(c => 1.05 / (lum(c) + 0.05) >= 3);
            // the song pill's tint, every hue: the soft white title reads on it (4.5:1), and dark text on the "light" look's pale wash
            double ink = Lum(Color.FromRgb(205, 205, 208)), dark = Lum(Color.FromRgb(28, 28, 30));
            for (int hue = 0; hue < 360; hue += 15)
            {
                Color t = NowBar.AlbumTone(new[] { Tone(hue, false), Tone(hue, false) }, false).Value, l = NowBar.AlbumTone(new[] { Tone(hue, false), Tone(hue, false) }, true).Value;
                ok &= (ink + 0.05) / (Lum(t) + 0.05) >= 4.5 && (Lum(l) + 0.05) / (dark + 0.05) >= 4.5 && Lum(t) > dark; // (and still a colour, not black)
            }
            ok &= NowBar.AlbumTone(null, false) == null;
            return (ok ? "PASS" : "FAIL") + " album colours (a dark cover's colours read on the islands' charcoal and on the white pills, a grey cover gives none; the song pill's tint reads under its title)";
        }
        internal static double Lum(Color c) { return 0.2126 * Lin(c.R) + 0.7152 * Lin(c.G) + 0.0722 * Lin(c.B); }
        static double Lin(byte v) { double c = v / 255.0; return c <= 0.03928 ? c / 12.92 : Math.Pow((c + 0.055) / 1.055, 2.4); }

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
