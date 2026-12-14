// Glass's HUD for volume, brightness, the keyboard light and the mic: one slim frosted pill at the top centre. It slides
// down from under the menu bar and fades ~1.5 s after the last key (iPhone style: shown in the island instead).
// Explorer's and G-Helper's duplicate popups are briefly masked while Glass identifies what changed (in games, G-Helper's
// shows: Glass's never comes over a game).
using System;
using System.Management;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class Hud : GlassWindow
    {
        enum Kind { Volume, Brightness, Keyboard, Mic }
        internal static readonly string[] PlacementLabels = { "Automatic", "Live Activity", "Floating popup" };
        static readonly string[] placementValues = { "auto", "island", "popup" };
        static readonly string[] placementKeys = { "hud_volume", "hud_brightness", "hud_keyboard", "hud_mic" };
        static Hud current;
        static WinEventProc osdProc;         // kept alive while hooked
        static DateTime lastHudChange, powerChanged; // changes with a Glass indicator, and last plug/unplug
        static ManagementEventWatcher bright; // kept alive while watching
        static System.IO.FileSystemWatcher ghelperConfig; // G-Helper saves the keyboard light's F-key steps there
        static int kbdShown = -2; // the keyboard light level last seen (-2: not read yet)
        static Kind lastKind;
        static long lastFeedback;
        const double RepeatWindowMs = 330;

        internal static int Placement(int kind)
        {
            int selected = Array.IndexOf(placementValues, Settings.Get(placementKeys[kind], Theme.IPhone ? "auto" : "popup"));
            return Math.Max(0, selected);
        }

        internal static void SetPlacement(int kind, int selection)
        {
            Settings.Set(placementKeys[kind], placementValues[selection]);
            lastFeedback = 0;
        }

        static bool UseIsland(int placement, bool occupied, bool repeating)
        {
            return placement == 1 || (placement == 0 && !occupied && !repeating);
        }

        static bool Repeat(Kind kind, Kind before, long previous, long now)
        {
            return kind != Kind.Mic && kind == before && previous > 0 && now >= previous &&
                (now - previous) * 1000.0 / System.Diagnostics.Stopwatch.Frequency <= RepeatWindowMs;
        }

        // The pill: icon | bar over a caption | value. The middle column is fixed, so nothing re-lays out as levels change
        const double W = 230, H = 50, Track = 118, Gap = 2, RayLen = 4.5, RayIn = 6.6;
        readonly SolidColorBrush ink = new SolidColorBrush(Colors.White), barInk = new SolidColorBrush(Colors.White); // own brushes: colours glide
        readonly Canvas speaker = new Canvas { Width = 22, Height = 22 }, sun = new Canvas { Width = 22, Height = 22 };
        readonly Path[] waves = new Path[3];
        readonly Path cross = new Path { Data = Geometry.Parse("M14.2,8.6 L19,13.4 M19,8.6 L14.2,13.4"), StrokeThickness = 1.6, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round, Opacity = 0 };
        readonly ScaleTransform rays = new ScaleTransform(1, 0.4, 0.9, RayLen); // shared by the 8 rays: they grow with the level
        readonly RotateTransform sunTurn = new RotateTransform(0, 11, 11);
        readonly TextBlock glyph = Dropdown.Glyph("", 16, Theme.Primary); // keyboard light / mic
        readonly Grid track = new Grid { Width = Track, Height = 6, VerticalAlignment = VerticalAlignment.Center };
        readonly Grid segments = new Grid { Width = Track, Height = 6, VerticalAlignment = VerticalAlignment.Center };
        readonly TranslateTransform fillMove = new TranslateTransform { X = -Track };
        readonly Border fill = new Border { Width = Track, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left };
        readonly TextBlock value = Dropdown.Text("", 13, Theme.Primary, true), micLabel = Dropdown.Text("", 13, Theme.Primary, true);
        readonly TextBlock caption = Dropdown.Text("", 11, Theme.Secondary, false), capGlyph = Dropdown.Glyph("", 10.5, Theme.Secondary);
        readonly StackPanel row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(16, 0, 16, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly DispatcherTimer life = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1500) };
        bool hiding;
        Kind shownKind = (Kind)(-1);
        int lit = -1, wavesLit = -1;

        public static void Start()
        {
            Volume.Changed += () => { Pop(Kind.Volume, Volume.Notified, Volume.Muted); Click(); };
            Volume.MicChanged += muted => Pop(Kind.Mic, 0, muted);
            Volume.WatchMic();
            var micDevices = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
            micDevices.Tick += (s, e) => Volume.WatchMic();
            micDevices.Start();
            Volume.OutputName(); // (read now, off the UI thread: the first pop has the name)
            // (plug / unplug: G-Helper switches the keyboard light to the other source's level; that level is taken as the new normal
            // once it settles, so a later key press compares with it, not with the old source's level)
            var kbdResync = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3.2) };
            kbdResync.Tick += (s, e) => { kbdResync.Stop(); if (kbdShown != -2) kbdShown = KeyboardLight.Level; };
            Microsoft.Win32.SystemEvents.PowerModeChanged += (s, e) => { powerChanged = DateTime.UtcNow; App.Wpf.Dispatcher.BeginInvoke(new Action(() => { kbdResync.Stop(); kbdResync.Start(); })); };
            try
            {
                bright = new ManagementEventWatcher(new ManagementScope(@"root\wmi"), new EventQuery("SELECT * FROM WmiMonitorBrightnessEvent"));
                bright.EventArrived += (s, e) =>
                {
                    int b = Convert.ToInt32(e.NewEvent["Brightness"]);
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                    {
                        // Not Windows dimming an idle screen, nor the brightness switching with the charger plugged/unplugged
                        if (Native.IdleSeconds() < 20 && (DateTime.UtcNow - powerChanged).TotalSeconds > 3) Pop(Kind.Brightness, b / 100.0, false);
                    }));
                };
                var w = bright;
                System.Threading.ThreadPool.QueueUserWorkItem(_ => { try { w.Start(); } catch (Exception e) { Log.Write(e); } }); // (WMI can take 20 s+ to connect at login: the freeze guard read that as a hang)
            }
            catch (Exception e) { Log.Write(e); }
            WatchKeyboardLight();
            // the pill made ahead (its window, and each kind laid out once) while nothing happens: the first key showed it 300 ms late
            var warm = new DispatcherTimer(DispatcherPriority.ApplicationIdle) { Interval = TimeSpan.FromSeconds(8) };
            warm.Tick += (s, e) => { warm.Stop(); Prewarm(); };
            warm.Start();
            // If there was no corresponding Glass status change, restore the Windows notice after 0.7 s.
            // The popup gets an empty visible area instead of being hidden: hiding flashed while a key is held (Explorer
            // shows it again on every step), an empty area stays invisible however often it's shown (tested: 0 of 38 samples)
            osdProc = (hook, ev, h, obj, child, thread, time) =>
            {
                if (obj != 0) return;
                bool helper = HelperOsd(h);
                if (!helper && !WindowsOsd(h)) return;
                // In a game G-Helper's popup is the one you see (Glass's stays out of games): its window is reused, so un-blank it
                if (helper && Glass.Focus.Gaming()) { Native.SetWindowRgn(h, IntPtr.Zero, true); return; }
                IntPtr region = Native.CreateRectRgn(0, 0, 0, 0);
                if (region == IntPtr.Zero) return;
                if (Native.SetWindowRgn(h, region, true) == 0) { Native.DeleteObject(region); return; }
                lock (blankedOsds) { blankedOsds.RemoveWhere(w => !Native.IsWindow(w)); blankedOsds.Add(h); }
                DateTime blanked = DateTime.UtcNow;
                var later = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(700) };
                later.Tick += (s, e) =>
                {
                    later.Stop();
                    if (GlassHandledPopup(lastHudChange, blanked) || !Native.IsWindow(h)) return;
                    Native.SetWindowRgn(h, IntPtr.Zero, true); // an unrelated Windows notice
                };
                later.Start();
            };
            Native.SetWinEventHook(0x8000, 0x8002, IntPtr.Zero, osdProc, 0, 0, Native.WINEVENT_OUTOFCONTEXT | Native.WINEVENT_SKIPOWNPROCESS); // created..shown
        }

        // The keyboard light keys are G-Helper's: it saves each step to its config, so a changed saved level = a key press.
        // Not right after plug / unplug (G-Helper switches to the other power source's level then)
        static void WatchKeyboardLight()
        {
            try
            {
                string dir = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "GHelper");
                if (!System.IO.Directory.Exists(dir)) return;
                var settle = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(120) }; // (one save is several write events)
                settle.Tick += (s, e) =>
                {
                    settle.Stop();
                    int lv = KeyboardLight.Level;
                    bool news = kbdShown != -2 && lv >= 0 && lv != kbdShown && (DateTime.UtcNow - powerChanged).TotalSeconds > 3;
                    kbdShown = lv;
                    if (news) Pop(Kind.Keyboard, lv / 3.0, false);
                };
                ghelperConfig = new System.IO.FileSystemWatcher(dir, "config.json") { NotifyFilter = System.IO.NotifyFilters.LastWrite | System.IO.NotifyFilters.Size };
                ghelperConfig.Changed += (s, e) => App.Wpf.Dispatcher.BeginInvoke(new Action(() => { settle.Stop(); settle.Start(); }));
                ghelperConfig.EnableRaisingEvents = true;
                kbdShown = KeyboardLight.Level;
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Popups blanked since start: their windows are reused and the empty area outlives Glass, so it's put back when
        // Glass quits, crashes or the freeze guard ends it (any thread: no WPF here)
        static readonly System.Collections.Generic.HashSet<IntPtr> blankedOsds = new System.Collections.Generic.HashSet<IntPtr>();
        public static void Unblank()
        {
            IntPtr[] list;
            lock (blankedOsds) { list = new IntPtr[blankedOsds.Count]; blankedOsds.CopyTo(list); blankedOsds.Clear(); }
            foreach (IntPtr h in list) if (Native.IsWindow(h)) Native.SetWindowRgn(h, IntPtr.Zero, true);
        }

        static bool GlassHandledPopup(DateTime changed, DateTime blanked)
        {
            return changed >= blanked.AddMilliseconds(-300);
        }

        // Explorer's hardware popup: that class, no title, from Explorer, popup-sized at the
        // bottom of the screen (or not placed yet, the moment it's created)
        static bool WindowsOsd(IntPtr h)
        {
            if (Native.ClassOf(h) != "XamlExplorerHostIslandWindow" || Native.GetWindowTextLength(h) != 0) return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid);
            if (exe == null || !exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase)) return false;
            RECT r;
            if (!Native.GetWindowRect(h, out r) || r.Width == 0) return true;
            var screen = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            return r.Width < screen.Width / 2 && r.Bottom >= screen.Bottom - 40;
        }

        // G-Helper's popup (mic on/off, modes): outside games blanked like Explorer's when Glass shows the same change
        static bool HelperOsd(IntPtr h)
        {
            if (!Native.ClassOf(h).StartsWith("WindowsForms10.", StringComparison.Ordinal) || Native.Title(h) != "FloatingNativeWindow") return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid);
            return exe != null && exe.EndsWith("\\GHelper.exe", StringComparison.OrdinalIgnoreCase);
        }

        public static void ShowForShot() { Pop(Kind.Volume, 0.6, false); } // --shot
        internal static void Prewarm()
        {
            if (current != null) return;
            try
            {
                current = new Hud();
                new System.Windows.Interop.WindowInteropHelper(current).EnsureHandle();
                foreach (Kind k in new[] { Kind.Brightness, Kind.Keyboard, Kind.Mic, Kind.Volume }) current.SetContents(k, 0.5, false);
                current.Root.Measure(new Size(W, H)); current.Root.Arrange(new Rect(0, 0, W, H));
            }
            catch (Exception e) { Log.Write(e); }
        }

        internal static void PerfPop(int kind, double level, bool flag) { Pop((Kind)kind, level, flag); } // --perf (IslandPerf): 0 volume, 1 brightness, 2 keyboard light, 3 mic
        internal static bool PerfFloating { get { return current != null && current.IsVisible && !current.hiding; } }

        // Volume click sound (Settings > General): a soft click at the new level, like macOS. Not while muted or in a
        // game, at most every 120 ms while a key is held
        static System.Media.SoundPlayer click;
        static DateTime clicked;
        static void Click()
        {
            if (!Settings.On("volume_click", false) || Volume.Muted || Glass.Focus.GameHold() != null || (DateTime.UtcNow - clicked).TotalMilliseconds < 120) return;
            clicked = DateTime.UtcNow;
            try
            {
                if (click == null)
                {
                    string f = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), @"Media\Windows Navigation Start.wav");
                    if (!System.IO.File.Exists(f)) return;
                    click = new System.Media.SoundPlayer(f);
                    click.Load();
                }
                click.Play();
            }
            catch (Exception e) { Log.Write("volume click: " + e.GetType().Name); }
        }

        static readonly string[] KbdNames = { "Off", "Low", "Med", "High" };
        static string KbdName(double level) { return KbdNames[Math.Max(0, Math.Min(3, (int)Math.Round(level * 3)))]; }

        // flag: muted (volume, mic)
        static void Pop(Kind kind, double level, bool flag)
        {
            if (Glass.Focus.Gaming() || (kind != Kind.Mic && Dropdown.IsOpen)) return; // (fullscreen video still gets it; games don't)
            lastHudChange = DateTime.UtcNow; // Windows' own popup is hidden only when Glass's shows
            level = Math.Max(0, Math.Min(1, level));
            long now = System.Diagnostics.Stopwatch.GetTimestamp();
            bool repeating = Repeat(kind, lastKind, lastFeedback, now);
            lastKind = kind;
            lastFeedback = now;
            NowBar island = NowBar.Current;
            if (island != null && UseIsland(Placement((int)kind), island.KeepActivityForHud, repeating))
            {
                bool mute = kind == Kind.Volume && (flag || level < 0.01);
                string g = kind == Kind.Mic ? (flag ? "" : "") : kind == Kind.Volume ? (mute ? "" : "") : kind == Kind.Keyboard ? "" : ""; // mic off / on, mute, speaker, keyboard, sun
                string label = kind == Kind.Mic ? (flag ? "Mic muted" : "Mic on") : kind == Kind.Volume && flag ? "Mute" : kind == Kind.Keyboard ? KbdName(level) : (int)Math.Round(level * 100) + "%";
                if (island.Alert(g, label, kind == Kind.Mic ? -1 : kind == Kind.Volume && flag ? 0 : level, kind == Kind.Mic && flag))
                {
                    if (current != null && current.IsVisible && !current.hiding) current.Away(); // (the pill from a moment ago goes)
                    return;
                }
            }
            if (island != null) island.EndHudAlert();
            if (current == null) current = new Hud();
            current.Set(kind, level, flag);
        }

        public static string PlacementCheck()
        {
            long first = System.Diagnostics.Stopwatch.Frequency;
            bool ok = UseIsland(0, false, false) && !UseIsland(0, true, false) && !UseIsland(0, false, true)
                && UseIsland(1, true, true) && !UseIsland(2, false, false);
            foreach (Kind kind in new[] { Kind.Volume, Kind.Brightness, Kind.Keyboard })
                ok &= Repeat(kind, kind, first, first + first / 4)
                    && !Repeat(kind, kind, first, first + first / 2);
            ok &= !Repeat(Kind.Mic, Kind.Mic, first, first) && !Repeat(Kind.Brightness, Kind.Volume, first, first)
                && !Repeat(Kind.Keyboard, Kind.Keyboard, 0, first);
            return (ok ? "PASS" : "FAIL") + " key feedback routing: automatic with active content and key repeats, explicit placement and burst reset";
        }

        public static string MicCheck()
        {
            Volume.WatchMic();
            var hud = new Hud();
            try
            {
                double screenWidth = SystemParameters.PrimaryScreenWidth;
                bool centred = Math.Abs(hud.Left + hud.Width / 2 - screenWidth / 2) < 0.1;
                hud.SetContents(Kind.Mic, 0, true);
                bool ok = Volume.MicAvailable && ReferenceEquals(hud.BackdropFill, Theme.Bar) && centred &&
                    hud.micLabel.Text == "Mic muted" && hud.track.Visibility == Visibility.Collapsed && hud.segments.Visibility == Visibility.Collapsed;
                hud.SetContents(Kind.Mic, 0, false);
                ok &= hud.micLabel.Text == "Mic on" && hud.micLabel.Visibility == Visibility.Visible;
                hud.SetContents(Kind.Volume, 0.5, false);
                ok &= hud.micLabel.Visibility == Visibility.Collapsed && hud.track.Visibility == Visibility.Visible && hud.value.Text == "50" &&
                    Math.Abs(hud.fillMove.X + Track / 2) < 0.1 && hud.wavesLit == 2 && hud.cross.Opacity == 0;
                hud.SetContents(Kind.Volume, 0.5, true);
                ok &= hud.value.Text == "Mute" && hud.wavesLit == 0 && hud.track.Opacity < 0.5;
                hud.SetContents(Kind.Brightness, 0.5, false);
                ok &= hud.segments.Visibility == Visibility.Visible && hud.segments.Children.Count == 16 && hud.lit == 8 && hud.value.Text == "50";
                hud.SetContents(Kind.Keyboard, 2 / 3.0, false);
                ok &= hud.segments.Children.Count == 3 && hud.lit == 2 && hud.value.Text == "Med";
                DateTime blanked = DateTime.UtcNow;
                ok &= GlassHandledPopup(blanked.AddMilliseconds(100), blanked) && GlassHandledPopup(blanked.AddMilliseconds(-100), blanked) &&
                    !GlassHandledPopup(blanked.AddMilliseconds(-700), blanked);
                ok &= Volume.ShortName("Headphones (Realtek(R) Audio)") == "Headphones" && Volume.ShortName("Speakers (2- WH-1000XM4)") == "WH-1000XM4" &&
                    Volume.ShortName("WH-1000XM4") == "WH-1000XM4" && Volume.ShortName(null) == null;
                return (ok ? "PASS" : "FAIL") + " HUD pill: centred, first-frame background, mic / volume / mute / brightness 16 steps / keyboard light, duplicate popup timing, device names";
            }
            finally { hud.Close(); }
        }

        Hud()
        {
            Topmost = true;
            NoActivate = true;
            ClickThrough = true; // (a layered window: click-through adds WS_EX_LAYERED, so it can't be one of the GPU see-through ones)
            ShowActivated = false;
            MotionArea = "brightness"; // Settings > Animations "Brightness change": the HUD's slide, glides and rays
            Radius = H / 2;
            BackdropFill = Theme.Bar;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            // the speaker: a body and three waves (lit by the level), a cross when muted
            speaker.Children.Add(new Path { Data = Geometry.Parse("M2,8.6 H5.2 L9.6,4.8 V17.2 L5.2,13.4 H2 Z"), Fill = ink });
            string[] arcs = { "M11.8,8.2 A4,4 0 0 1 11.8,13.8", "M13.9,6.1 A7,7 0 0 1 13.9,15.9", "M16.1,3.9 A10,10 0 0 1 16.1,18.1" };
            for (int i = 0; i < 3; i++)
            {
                waves[i] = new Path { Data = Geometry.Parse(arcs[i]), Stroke = ink, StrokeThickness = 1.6, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
                speaker.Children.Add(waves[i]);
            }
            cross.Stroke = ink;
            speaker.Children.Add(cross);
            // the sun: a disc and 8 rays that grow and turn a little with the level
            var disc = new Ellipse { Width = 8, Height = 8, Fill = ink };
            Canvas.SetLeft(disc, 7); Canvas.SetTop(disc, 7);
            sun.Children.Add(disc);
            for (int i = 0; i < 8; i++)
            {
                var ray = new Rectangle { Width = 1.8, Height = RayLen, RadiusX = 0.9, RadiusY = 0.9, Fill = ink };
                Canvas.SetLeft(ray, 11 - 0.9); Canvas.SetTop(ray, 11 - RayIn - RayLen);
                var t = new TransformGroup();
                t.Children.Add(rays);
                t.Children.Add(new RotateTransform(i * 45, 0.9, RayLen + RayIn));
                ray.RenderTransform = t;
                sun.Children.Add(ray);
            }
            sun.RenderTransform = sunTurn;
            glyph.Foreground = ink;
            var icon = new Grid { Width = 22, Height = 22, VerticalAlignment = VerticalAlignment.Center };
            icon.Children.Add(speaker); icon.Children.Add(sun); icon.Children.Add(glyph);
            glyph.HorizontalAlignment = HorizontalAlignment.Center; glyph.VerticalAlignment = VerticalAlignment.Center;
            // the volume level: the full-width fill slid left inside the rounded track (a transform: no layout as it glides)
            track.Children.Add(new Border { CornerRadius = new CornerRadius(3), Background = Theme.Fill });
            fill.Background = barInk;
            fill.RenderTransform = fillMove;
            track.Children.Add(fill);
            track.Clip = new RectangleGeometry(new Rect(0, 0, Track, 6), 3, 3);
            micLabel.VerticalAlignment = VerticalAlignment.Center;
            var barRow = new Grid { Height = 16 };
            barRow.Children.Add(track); barRow.Children.Add(segments); barRow.Children.Add(micLabel);
            var capRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 2, 0, 0) };
            capGlyph.Margin = new Thickness(0, 1, 5, 0);
            capGlyph.VerticalAlignment = VerticalAlignment.Center;
            caption.TextTrimming = TextTrimming.CharacterEllipsis;
            caption.MaxWidth = Track - 16;
            capRow.Children.Add(capGlyph); capRow.Children.Add(caption);
            var mid = new StackPanel { Width = Track, Margin = new Thickness(12, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
            mid.Children.Add(barRow); mid.Children.Add(capRow);
            value.Width = 36;
            value.TextAlignment = TextAlignment.Right;
            value.VerticalAlignment = VerticalAlignment.Top;
            value.Margin = new Thickness(0, 0, 0, 0);
            var valueBox = new Grid { Height = 16 + 2 + 15, VerticalAlignment = VerticalAlignment.Center }; // (the number sits on the bar's line)
            valueBox.Children.Add(value);
            row.Children.Add(icon); row.Children.Add(mid); row.Children.Add(valueBox);
            Root.Children.Add(row);
            GlassWidth = W;
            Root.Height = H;
            Height = H + 2 * Shadow;
            Left = (SystemParameters.PrimaryScreenWidth - W) / 2 - Shadow;
            Top = (MenuBar.Current != null && !MenuBar.Current.Off ? MenuBar.BarHeight : 0) + 8 - Shadow;
            life.Tick += (s, e) => Away();
            Closed += (s, e) => Follow(shown, false);
        }

        // Fades away, lifting a little back under the bar (not if it popped up again meanwhile)
        void Away()
        {
            life.Stop();
            hiding = true;
            Action done = () => { if (hiding) { Hide(); hiding = false; } };
            if (Motion.On("brightness")) SlideOut(-8, done); else done();
        }

        void SetContents(Kind kind, double level, bool flag)
        {
            bool glide = IsVisible && !hiding && shownKind == kind && Motion.On("brightness");
            bool fresh = shownKind != kind;
            if (fresh && IsVisible && !hiding && Motion.On("brightness")) row.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(Motion.Ms("brightness", 180))) { EasingFunction = Motion.Decelerate }); // (volume to brightness while showing: the new one fades in)
            shownKind = kind;
            Visibility on = Visibility.Visible, off = Visibility.Collapsed;
            speaker.Visibility = kind == Kind.Volume ? on : off;
            sun.Visibility = kind == Kind.Brightness ? on : off;
            glyph.Visibility = kind == Kind.Keyboard || kind == Kind.Mic ? on : off;
            track.Visibility = kind == Kind.Volume ? on : off;
            segments.Visibility = kind == Kind.Brightness || kind == Kind.Keyboard ? on : off;
            micLabel.Visibility = kind == Kind.Mic ? on : off;
            // Settings > General "Icon Colours": brightness yellow, volume blue, red when muted (the word "Mute" is always red)
            bool tint = IconColors.On("hud"), red = flag && (kind == Kind.Mic || kind == Kind.Volume);
            Color primary = ((SolidColorBrush)Theme.Primary).Color;
            Color iconTo = red ? (tint ? IconColors.Red : primary) : tint && kind == Kind.Brightness ? IconColors.Yellow : primary;
            Color barTo = !tint ? primary : kind == Kind.Volume ? IconColors.Blue : kind == Kind.Brightness ? IconColors.Yellow : primary;
            Paint(ink, iconTo, glide); Paint(barInk, barTo, glide);
            value.Foreground = red ? IconColors.Brush(IconColors.Red) : Theme.Primary;
            micLabel.Foreground = value.Foreground;
            capGlyph.Visibility = kind == Kind.Volume ? on : off;
            switch (kind)
            {
                case Kind.Mic:
                    glyph.Text = flag ? "" : "";
                    micLabel.Text = flag ? "Mic muted" : "Mic on";
                    value.Text = "";
                    caption.Text = "Microphone";
                    break;
                case Kind.Volume:
                    string dev = Volume.OutputName();
                    capGlyph.Text = Volume.IsHeadphones(dev) ? "" : ""; // headphones / speakers
                    caption.Text = Volume.ShortName(dev) ?? "Volume";
                    value.Text = flag ? "Mute" : ((int)Math.Round(level * 100)).ToString();
                    Waves(flag ? 0 : level <= 0.005 ? 0 : level < 0.34 ? 1 : level < 0.67 ? 2 : 3, flag, glide);
                    Fade(track, flag ? 0.35 : 1, glide);
                    Follow(level, glide); // (muted: the bar stays at the level, dimmed)
                    break;
                case Kind.Brightness:
                    caption.Text = "Brightness";
                    value.Text = ((int)Math.Round(level * 100)).ToString();
                    Segments(16, (int)Math.Round(level * 16), glide && !fresh);
                    double grow = 0.4 + 0.6 * level, turn = 30 * level; // the rays grow (and the sun turns a little) with the level
                    if (glide)
                    {
                        var d = TimeSpan.FromMilliseconds(Motion.Ms("brightness", 240));
                        rays.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(grow, d) { EasingFunction = Motion.Decelerate });
                        sunTurn.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(turn, d) { EasingFunction = Motion.Decelerate });
                    }
                    else
                    {
                        rays.BeginAnimation(ScaleTransform.ScaleYProperty, null); rays.ScaleY = grow;
                        sunTurn.BeginAnimation(RotateTransform.AngleProperty, null); sunTurn.Angle = turn;
                    }
                    break;
                case Kind.Keyboard:
                    glyph.Text = "";
                    caption.Text = "Keyboard light";
                    value.Text = KbdName(level);
                    Segments(3, (int)Math.Round(level * 3), glide && !fresh);
                    break;
            }
        }

        static void Paint(SolidColorBrush b, Color to, bool glide)
        {
            if (b.Color == to && !b.HasAnimatedProperties) return;
            if (!glide) { b.BeginAnimation(SolidColorBrush.ColorProperty, null); b.Color = to; return; }
            b.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, TimeSpan.FromMilliseconds(Motion.Ms("brightness", 200))) { EasingFunction = Motion.Standard });
        }

        static void Fade(UIElement e, double to, bool glide)
        {
            if (glide) GlassWindow.Fade(e, to, Motion.Ms("brightness", 160));
            else { e.BeginAnimation(OpacityProperty, null); e.Opacity = to; }
        }

        // The speaker's waves light up one by one with the level; muted, they go out and a cross comes in
        void Waves(int n, bool muted, bool glide)
        {
            if (n != wavesLit) { wavesLit = n; for (int i = 0; i < 3; i++) Fade(waves[i], i < n ? 1 : muted ? 0 : 0.22, glide); }
            Fade(cross, muted ? 1 : 0, glide);
        }

        // n segments (16 for brightness, like its keys; 3 for the keyboard light), the first `on` lit
        void Segments(int n, int on, bool glide)
        {
            if (segments.Children.Count != n)
            {
                segments.Children.Clear();
                double w = (Track - Gap * (n - 1)) / n;
                for (int i = 0; i < n; i++)
                    segments.Children.Add(new Border { Width = w, Height = 6, CornerRadius = new CornerRadius(Math.Min(3, w / 2)), HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(i * (w + Gap), 0, 0, 0), Background = barInk, Opacity = 0.22 });
                lit = 0;
                glide = false;
            }
            on = Math.Max(0, Math.Min(n, on));
            for (int i = 0; i < n; i++)
            {
                bool now = i < on, was = i < lit;
                if (now != was || !glide) Fade(segments.Children[i], now ? 1 : 0.22, glide);
            }
            lit = on;
        }

        // The volume bar follows the level frame by frame (eased toward it): a held key's quick steps blend into one
        // smooth glide that speeds up while the key is held, instead of restarting an animation on every step.
        // Runs only while it moves; per frame it sets one transform (no layout)
        double shown, goal;
        TimeSpan lastFrame;
        bool following;
        void Follow(double to, bool glide)
        {
            goal = to;
            if (glide) { if (!following) { following = true; lastFrame = TimeSpan.Zero; CompositionTarget.Rendering += Frame; } return; }
            if (following) { following = false; CompositionTarget.Rendering -= Frame; }
            shown = to;
            fillMove.X = Track * (shown - 1);
        }

        void Frame(object s, EventArgs e)
        {
            TimeSpan now = ((RenderingEventArgs)e).RenderingTime;
            if (now == lastFrame) return; // (Rendering can come twice for one frame)
            double dt = lastFrame == TimeSpan.Zero ? 1 / 60.0 : Math.Min(0.05, (now - lastFrame).TotalSeconds);
            lastFrame = now;
            shown += (goal - shown) * (1 - Math.Exp(-dt / (Motion.Ms("brightness", 70) / 1000.0 + 0.001)));
            if (Math.Abs(goal - shown) < 0.002) { Follow(goal, false); return; }
            fillMove.X = Track * (shown - 1);
        }

        void Set(Kind kind, double level, bool flag)
        {
            if (!IsVisible) BackdropFill = Theme.Bar; // (the first frame: the bar's colour, until its glass is read)
            SetContents(kind, level, flag);
            life.Stop();
            life.Start();
            if (IsVisible && !hiding) return;
            hiding = false;
            Show();
            if (Motion.On("brightness")) Rise(-12, "brightness", 320); // slides down from under the menu bar
            else SpringIn(1); // (animations off: just there)
        }
    }

    public static partial class Volume
    {
        // The output's name ("Headphones (Realtek(R) Audio)"): read off the UI thread at most every 3 s, the last one
        // returned at once (an endpoint list is a few ms of COM; a held key asks ~30 times a second)
        static string outputName;
        static DateTime outputRead = DateTime.MinValue;
        static bool outputReading;
        public static string OutputName()
        {
            if (!outputReading && (DateTime.UtcNow - outputRead).TotalSeconds > 3)
            {
                outputReading = true;
                outputRead = DateTime.UtcNow;
                System.Threading.ThreadPool.QueueUserWorkItem(_ =>
                {
                    try { foreach (var d in Devices(false)) if (d.Item2) outputName = d.Item1; }
                    catch (Exception e) { Log.Write(e); }
                    finally { outputReading = false; }
                });
            }
            return outputName;
        }

        // "Speakers (Realtek(R) Audio)" -> "Speakers"; Bluetooth's "Headphones (2- WH-1000XM4)" says more by its device: "WH-1000XM4"
        public static string ShortName(string name)
        {
            if (string.IsNullOrEmpty(name)) return null;
            int open = name.IndexOf(" (", StringComparison.Ordinal);
            if (open <= 0 || !name.EndsWith(")")) return name;
            string kind = name.Substring(0, open), inner = name.Substring(open + 2, name.Length - open - 3);
            inner = System.Text.RegularExpressions.Regex.Replace(inner, @"^\d+- ", "");
            bool generic = inner.IndexOf("Audio", StringComparison.OrdinalIgnoreCase) >= 0 || inner.IndexOf("Realtek", StringComparison.OrdinalIgnoreCase) >= 0 || inner.IndexOf("High Definition", StringComparison.OrdinalIgnoreCase) >= 0;
            return generic || inner.Length == 0 ? kind : inner;
        }

        public static bool IsHeadphones(string name)
        {
            if (name == null) return false;
            foreach (string w in new[] { "Headphone", "Headset", "Buds", "AirPods", "Earphone", "WH-", "WF-" }) if (name.IndexOf(w, StringComparison.OrdinalIgnoreCase) >= 0) return true;
            return false;
        }
    }
}
