// Glass: a macOS 27 "Golden Gate"-style dock, Spotlight, Apps grid and desktop widgets for Windows 11.
// Own process, no injection. Real live frosted glass (acrylic) on its own windows, spring animations.
// Settings live next to the exe in glass-settings.txt.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    // ---------------------------------------------------------------- settings / log

    public static class Settings
    {
        public static readonly string Dir = Path.GetDirectoryName(Process.GetCurrentProcess().MainModule.FileName);
        static readonly string FilePath = Path.Combine(Dir, "glass-settings.txt");
        static Dictionary<string, string> values;
        static readonly object gate = new object(); // read from background threads too (games scan, crash handler)
        static bool unread; // the file exists but couldn't be read: never write over it (that would wipe every setting)
        static readonly Dictionary<string, string> changed = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase); // set this session: written over what's on disk (an edit made there meanwhile is kept)

        static Dictionary<string, string> ReadSettings(string path, Dictionary<string, string> pending)
        {
            var disk = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            string[] lines;
            try { lines = File.ReadAllLines(path, Encoding.UTF8); }
            catch (FileNotFoundException) { lines = new string[0]; }
            foreach (string line in lines)
            {
                int i = line.IndexOf('=');
                if (i > 0 && !line.StartsWith("#")) disk[line.Substring(0, i).Trim()] = line.Substring(i + 1).Trim();
            }
            if (pending != null) foreach (var entry in pending) disk[entry.Key] = entry.Value;
            return disk;
        }

        static void Reload(int attempts)
        {
            if (values == null) values = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            unread = true;
            for (int i = 0; i < attempts; i++)
            {
                try { values = ReadSettings(FilePath, values); unread = false; return; }
                catch (Exception e) { if (i + 1 == attempts) Log.Write(e); else System.Threading.Thread.Sleep(300); }
            }
        }

        public static string Get(string key, string def)
        {
            lock (gate)
            {
                if (values == null) Reload(3);
                string v;
                return values.TryGetValue(key, out v) ? v : def;
            }
        }

        public static bool On(string key, bool def) { return Get(key, def ? "1" : "0") == "1"; }
        public static double Num(string key, double def)
        {
            double d;
            return double.TryParse(Get(key, ""), System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out d) ? d : def;
        }

        public static void Set(string key, string value)
        {
            lock (gate)
            {
                if (values == null) Reload(3);
                else if (unread) Reload(1);
                string old;
                if (!unread && values.TryGetValue(key, out old) && old == value) return; // (unchanged: no write)
                values[key] = value;
                changed[key] = value;
                if (unread || NoSave) return;
                try { values = ReadSettings(FilePath, changed); } catch (Exception) { } // (file busy: what Glass knows)
                Save(values);
            }
        }

        // In memory only: test pictures change settings without writing the file (MenuBar.BarShots)
        public static bool NoSave;

        // Forgets every setting whose name starts with prefix (back to the defaults)
        public static void Clear(string prefix)
        {
            lock (gate)
            {
                if (values == null) Reload(3);
                else if (unread) Reload(1);
                if (unread) return;
                if (NoSave) { foreach (string k in values.Keys.Where(k => k.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)).ToList()) { values.Remove(k); changed.Remove(k); } return; }
                try { values = ReadSettings(FilePath, changed); } catch (Exception) { }
                foreach (string k in values.Keys.Where(k => k.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)).ToList()) { values.Remove(k); changed.Remove(k); }
                Save(values);
            }
        }

        // The banner registry changes must not start until their recovery list is on disk.
        public static bool TrySetPersisted(string key, string value)
        {
            lock (gate)
            {
                if (values == null) Reload(3);
                else if (unread) Reload(1);
                if (unread) return false;
                var pending = new Dictionary<string, string>(changed, StringComparer.OrdinalIgnoreCase);
                pending[key] = value;
                Dictionary<string, string> next;
                try { next = ReadSettings(FilePath, pending); }
                catch (Exception) { next = new Dictionary<string, string>(values, StringComparer.OrdinalIgnoreCase); next[key] = value; }
                if (!Save(next)) return false;
                changed[key] = value;
                values = next;
                return true;
            }
        }

        static string OneLine(string s) { return s == null ? "" : s.Replace('\r', ' ').Replace('\n', ' '); }

        static bool Save(Dictionary<string, string> snapshot)
        {
            try
            {
                var sb = new StringBuilder("# Glass settings (key=value). Edit while Glass is closed, or use the tray menu.\r\n");
                // (one line each: a value holding a line break, e.g. an app's name in Screen Time, would add a setting of its own)
                foreach (var kv in snapshot.OrderBy(k => k.Key)) sb.Append(OneLine(kv.Key)).Append('=').Append(OneLine(kv.Value)).Append("\r\n");
                string tmp = FilePath + ".tmp";
                byte[] bytes = new UTF8Encoding(false).GetBytes(sb.ToString());
                using (var f = new FileStream(tmp, FileMode.Create, FileAccess.Write)) { f.Write(bytes, 0, bytes.Length); f.Flush(true); } // (on disk before the swap: a power cut could leave a zeroed file)
                if (File.Exists(FilePath)) File.Replace(tmp, FilePath, FilePath + ".bak"); else File.Move(tmp, FilePath);
                return true;
            }
            catch (Exception e) { Log.Write(e); return false; }
        }

        public static string RecoveryCheck()
        {
            string temp = Path.Combine(Path.GetTempPath(), "Glass-settings-check-" + Guid.NewGuid().ToString("N"));
            try
            {
                File.WriteAllLines(temp, new[] { "keep=disk", "change=old" });
                var pending = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { { "change", "new" } };
                bool blocked = false;
                using (File.Open(temp, FileMode.Open, FileAccess.Read, FileShare.None))
                {
                    try { ReadSettings(temp, pending); }
                    catch (IOException) { blocked = true; }
                }
                var merged = ReadSettings(temp, pending);
                return (blocked && merged["keep"] == "disk" && merged["change"] == "new" ? "PASS" : "FAIL") +
                    " settings recovery: merge session changes after a file lock clears";
            }
            finally { File.Delete(temp); }
        }

        public static void Set(string key, double v) { Set(key, v.ToString("0.##", System.Globalization.CultureInfo.InvariantCulture)); }
    }

    public static class Log
    {
        static readonly object writing = new object(); // (written from several threads: a second writer at the same moment lost its line)
        public static void Write(object e)
        {
            try
            {
                string path = Path.Combine(Settings.Dir, "glass-errors.log");
                lock (writing)
                {
                    if (File.Exists(path) && new FileInfo(path).Length > 1024 * 1024) { File.Copy(path, path + ".old", true); File.Delete(path); } // kept to ~1 MB (+ the one before)
                    File.AppendAllText(path, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + "  " + e + "\r\n");
                }
            }
            catch { }
        }
    }

    // ---------------------------------------------------------------- look

    public static class Theme
    {
        public static readonly FontFamily Text = new FontFamily("Segoe UI Variable Text, Segoe UI");
        public static readonly FontFamily Display = new FontFamily("Segoe UI Variable Display, Segoe UI");
        // Text and fills: white on dark glass, dark on light glass. Not frozen: Appearance changes their colour in
        // place, and every window using them follows at once
        public static readonly SolidColorBrush Primary = new SolidColorBrush(), Secondary = new SolidColorBrush(), Faint = new SolidColorBrush(),
            Fill = new SolidColorBrush(), FillHover = new SolidColorBrush(), FillHover2 = new SolidColorBrush(), Bar = new SolidColorBrush(), // Bar: the menu bar
            BarInk = new SolidColorBrush(), // the menu bar's text and icons
            OnFill = new SolidColorBrush(), OnInk = new SolidColorBrush(), // a switched-on button: white on dark glass, accent blue on light (white vanished there)
            Track = new SolidColorBrush(); // a slider's empty track: a clear grey on white menus too (FillHover vanished there)
        // BarInk: soft ~80% white on the dark bar (less OLED wear, all day on screen)
        public static bool Light { get; private set; }

        static Theme() { SetLight(false); }

        public static void SetLight(bool light)
        {
            Light = light;
            byte c = light ? (byte)20 : (byte)255; // the ink: near-black or white
            Primary.Color = Color.FromArgb(light ? (byte)235 : (byte)240, c, c, (byte)(light ? 26 : 255));
            Secondary.Color = Color.FromArgb(light ? (byte)150 : (byte)160, c, c, c);
            Faint.Color = Color.FromArgb(light ? (byte)80 : (byte)90, c, c, c);
            Fill.Color = Color.FromArgb(light ? (byte)18 : (byte)26, c, c, c);
            FillHover.Color = Color.FromArgb(light ? (byte)32 : (byte)46, c, c, c);
            FillHover2.Color = Color.FromArgb(light ? (byte)52 : (byte)76, c, c, c); // hover on something already light
            Bar.Color = light ? Color.FromRgb(236, 236, 240) : Colors.Black;
            BarInk.Color = light ? Primary.Color : Color.FromRgb(205, 205, 208);
            OnFill.Color = light ? Color.FromRgb(10, 132, 255) : Color.FromArgb(240, 255, 255, 255);
            OnInk.Color = light ? Colors.White : Color.FromRgb(28, 28, 34);
            Track.Color = light ? Color.FromArgb(46, 20, 20, 26) : FillHover.Color;
        }
        public static readonly Brush Selected = Freeze(new SolidColorBrush(Color.FromArgb(70, 120, 170, 255)));
        public static readonly Brush Accent = Freeze(new SolidColorBrush(Color.FromRgb(10, 132, 255)));
        public static readonly Brush Green = Freeze(new SolidColorBrush(Color.FromRgb(48, 209, 88)));
        public static readonly Brush Amber = Freeze(new SolidColorBrush(Color.FromRgb(255, 179, 64)));

        static Brush Freeze(Brush b) { b.Freeze(); return b; }

        // iPhone style (Settings > General): squircle glass corners, press-down, springier close and resize, system
        // alerts in the island, cards tinted with their activity's colour, banners out of the island, lists that
        // stretch at their ends. Off: everything as before.
        public static bool IPhone = Settings.On("iphone", false);

        // Reduce motion (Settings > General): springs settle without overshoot and nothing swells; fades stay
        public static bool ReduceMotion = Settings.On("reduce_motion", false);

        // Soft highlight while the mouse is over b (rest = its normal background)
        public static Border Hover(Border b, Brush rest)
        {
            b.Background = rest;
            b.MouseEnter += (s, e) => b.Background = FillHover;
            b.MouseLeave += (s, e) => b.Background = rest;
            Pressable(b);
            return b;
        }

        // iPhone style: a press sinks it a little, letting go springs it back
        static readonly System.Runtime.CompilerServices.ConditionalWeakTable<UIElement, ScaleTransform> presses = new System.Runtime.CompilerServices.ConditionalWeakTable<UIElement, ScaleTransform>();
        public static void Pressable(UIElement b)
        {
            b.PreviewMouseLeftButtonDown += (s, e) =>
            {
                Press(b, true);
                // let go anywhere: the window's own release (a swipe that captured the mouse kept the button pressed in)
                var w = Window.GetWindow(b);
                if (w == null || !IPhone) return;
                MouseButtonEventHandler up = null;
                up = (s2, e2) => { w.PreviewMouseLeftButtonUp -= up; Press(b, false); };
                w.PreviewMouseLeftButtonUp += up;
            };
            b.MouseLeave += (s, e) => Press(b, false);
            b.IsVisibleChanged += (s, e) => { if (!b.IsVisible) Press(b, false); };
        }

        static void Press(UIElement b, bool down)
        {
            ScaleTransform st;
            if (!presses.TryGetValue(b, out st) || b.RenderTransform != st)
            {
                if (!down || !IPhone || (b.RenderTransform != null && b.RenderTransform != Transform.Identity)) return; // (never takes over a transform of its own)
                st = new ScaleTransform(1, 1);
                presses.Remove(b); presses.Add(b, st);
                b.RenderTransformOrigin = new Point(0.5, 0.5);
                b.RenderTransform = st;
            }
            if (down && !IPhone) return;
            if (!down && st.ScaleX == 1 && !st.HasAnimatedProperties) return;
            var a = down ? new DoubleAnimation(0.94, TimeSpan.FromMilliseconds(90)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } }
                         : new DoubleAnimation(1, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Spring() };
            if (!down) a.Completed += (s, e) => // (settled: no animation left holding it, so a later leave costs nothing)
            {
                if (Math.Abs(st.ScaleX - 1) > 0.001) return; // (pressed again meanwhile)
                st.BeginAnimation(ScaleTransform.ScaleXProperty, null); st.BeginAnimation(ScaleTransform.ScaleYProperty, null);
                st.ScaleX = st.ScaleY = 1;
            };
            st.BeginAnimation(ScaleTransform.ScaleXProperty, a);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, a);
        }

        // --shot: press-down and the rubber band act only in iPhone style, and never take over an element's own transform
        public static string FeelCheck()
        {
            bool was = IPhone;
            try
            {
                Func<UIElement, bool> press = e => { e.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left) { RoutedEvent = UIElement.PreviewMouseLeftButtonDownEvent }); return true; };
                Func<bool, Transform> wheel = on =>
                {
                    IPhone = on;
                    var list = new StackPanel();
                    Rubber(new ScrollViewer { Content = list }).RaiseEvent(new MouseWheelEventArgs(Mouse.PrimaryDevice, 0, 120) { RoutedEvent = UIElement.PreviewMouseWheelEvent });
                    return list.RenderTransform;
                };
                IPhone = false;
                var plain = Hover(new Border(), Brushes.Transparent);
                press(plain);
                bool ok = plain.RenderTransform == Transform.Identity;
                IPhone = true;
                press(plain);
                ok &= plain.RenderTransform is ScaleTransform;
                var own = Hover(new Border { RenderTransform = new RotateTransform(5) }, Brushes.Transparent);
                press(own);
                ok &= own.RenderTransform is RotateTransform;
                ok &= wheel(true) is TranslateTransform && wheel(false) == Transform.Identity;
                return (ok ? "PASS" : "FAIL") + " iPhone style feel: press-down and rubber band only when on, never over an element's own transform";
            }
            finally { IPhone = was; }
        }

        // Smooth wheel scrolling: each notch moves a target and the list eases there, frame by frame on the frame's own clock
        // (a plain ScrollViewer jumped 48 px a notch: jittery). Only the scroll offset changes per frame (an arrange of the
        // list's position, no measuring). Add it after any wheel handler of the list's own (a handled wheel is left alone).
        public static ScrollViewer Smooth(ScrollViewer sv)
        {
            double target = double.NaN;
            TimeSpan last = TimeSpan.Zero;
            EventHandler frame = null;
            frame = (s, e) =>
            {
                TimeSpan now = ((RenderingEventArgs)e).RenderingTime;
                double dt = last == TimeSpan.Zero ? 8.3 : (now - last).TotalMilliseconds;
                last = now;
                if (dt <= 0) return;
                double at = sv.VerticalOffset, next = at + (target - at) * (1 - Math.Exp(-dt / 65.0)); // (about 200 ms to settle, whatever the frame rate)
                if (Math.Abs(target - next) < 0.5 || !sv.IsVisible) { next = target; CompositionTarget.Rendering -= frame; target = double.NaN; }
                sv.ScrollToVerticalOffset(next);
            };
            sv.PreviewMouseWheel += (s, e) =>
            {
                if (e.Handled) return;
                bool gliding = !double.IsNaN(target);
                // at an end with nothing gliding: Rubber's stretch takes it
                if (!gliding && (e.Delta > 0 && sv.VerticalOffset <= 0 || e.Delta < 0 && sv.VerticalOffset >= sv.ScrollableHeight - 0.5)) return;
                e.Handled = true;
                target = Math.Max(0, Math.Min(sv.ScrollableHeight, (gliding ? target : sv.VerticalOffset) - e.Delta * 0.6));
                if (!gliding) { last = TimeSpan.Zero; CompositionTarget.Rendering += frame; }
            };
            return sv;
        }

        // iPhone style: a list scrolled past its end stretches a little and springs back
        public static ScrollViewer Rubber(ScrollViewer sv)
        {
            double pull = 0;
            TranslateTransform move = null;
            var rest = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(140) };
            rest.Tick += (s, e) =>
            {
                rest.Stop();
                pull = 0;
                if (move != null) move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(480)) { EasingFunction = new Spring() });
            };
            sv.PreviewMouseWheel += (s, e) =>
            {
                if (!IPhone) return;
                for (var d = e.OriginalSource as DependencyObject; d != null && d != sv; d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d))
                    if (d is PillSlider) return; // (a slider takes the wheel itself)
                bool top = e.Delta > 0 && sv.VerticalOffset <= 0, bottom = e.Delta < 0 && sv.VerticalOffset >= sv.ScrollableHeight - 0.5;
                if (!top && !bottom) return;
                var c = sv.Content as FrameworkElement;
                if (c == null) return;
                if (move == null)
                {
                    if (c.RenderTransform != null && c.RenderTransform != Transform.Identity) return;
                    move = new TranslateTransform();
                    c.RenderTransform = move;
                }
                // harder the further it's pulled (a touchpad's small steps add up like a wheel's notch)
                pull += Math.Sign(e.Delta) * Math.Min(1, Math.Abs(e.Delta) / 120.0) * 12 * (1 - Math.Min(1, Math.Abs(pull) / 32));
                move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(pull, TimeSpan.FromMilliseconds(70)));
                rest.Stop(); rest.Start();
            };
            return sv;
        }
    }

    // Damped spring: fast start, ~4% overshoot, settles (like SwiftUI's default spring)
    public class Spring : EasingFunctionBase
    {
        public Spring() { EasingMode = EasingMode.EaseIn; }
        protected override double EaseInCore(double t) { return Theme.ReduceMotion ? 1 - Math.Pow(1 - t, 3) : 1 - Math.Exp(-7 * t) * Math.Cos(7 * t); }
        protected override Freezable CreateInstanceCore() { return new Spring(); }
    }

    // ---------------------------------------------------------------- glass window base

    // A Liquid Glass window: the glass itself is drawn by LiquidEffect over a capture of what's behind the
    // window; Root (inside a margin that holds the shadow) is where content goes and defines the glass shape.
    public class GlassWindow : Window
    {
        public IntPtr Handle { get; private set; }
        protected readonly Grid Root = new Grid { VerticalAlignment = VerticalAlignment.Top };
        protected readonly Border Sheet = new Border();
        readonly Grid frame = new Grid();
        // A Border painted with the captured picture, not an Image: an Image counts its picture's size toward the window's,
        // so every capture made auto-sized windows bigger (widgets grew to 915 px tall, menus to the screen width)
        readonly Border backdrop = new Border();
        readonly LiquidEffect glass = new LiquidEffect();
        readonly Border sheen = new Border { IsHitTestVisible = false, Opacity = 0 };
        readonly RadialGradientBrush sheenBrush;
        readonly ScaleTransform scale = new ScaleTransform(1, 1);
        readonly TranslateTransform slide = new TranslateTransform(); // (banners spring down: SlideIn)
        readonly DispatcherTimer live = new DispatcherTimer(DispatcherPriority.Background),
            resized = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(200) };
        internal double BackdropOffset;
        protected bool NoActivate, ClickThrough, RoundCorners = true;
        protected double Radius = 22, Milk = -0.05, LiveSeconds, Highlight = 0.55;  // Milk: >0 lighter, <0 darker glass (contrast for text); Highlight: rim light
        protected int Soften = 3;                                // backdrop blur: capture downscale factor
        public const double Shadow = 26;

        public GlassWindow()
        {
            WindowStyle = WindowStyle.None;
            AllowsTransparency = true;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            Background = Brushes.Transparent;
            UseLayoutRounding = true;
            TextOptions.SetTextFormattingMode(this, TextFormattingMode.Ideal);
            TextOptions.SetTextRenderingMode(this, TextRenderingMode.Grayscale);

            Root.Children.Add(Sheet);
            // Liquid-glass light: a soft highlight that follows the mouse while it's over the window
            sheenBrush = new RadialGradientBrush { RadiusX = 0.55, RadiusY = 1.2, GradientOrigin = new Point(0.5, 0), Center = new Point(0.5, 0) };
            sheenBrush.GradientStops.Add(new GradientStop(Color.FromArgb(30, 255, 255, 255), 0));
            sheenBrush.GradientStops.Add(new GradientStop(Color.FromArgb(0, 255, 255, 255), 1));
            sheen.Background = sheenBrush;
            Root.Children.Add(sheen);

            RenderOptions.SetBitmapScalingMode(backdrop, BitmapScalingMode.Linear);
            backdrop.Effect = glass;
            frame.Children.Add(backdrop);
            frame.Children.Add(Root);
            frame.RenderTransformOrigin = new Point(0.5, 0.5);
            var moves = new TransformGroup();
            moves.Children.Add(scale); moves.Children.Add(slide);
            frame.RenderTransform = moves;
            Content = frame;

            Root.SizeChanged += (s, e) => PlaceGlass();
            SizeChanged += (s, e) => { PlaceGlass(); if (IsVisible && !CaptureOnce) QueueBackdrop(); };
            resized.Tick += (s, e) => { resized.Stop(); if (IsVisible) Refresh(); };
            // Skipped while something covers the window (a maximized app over a widget): nothing to see, and each
            // capture briefly stalls the UI thread (the dock's magnification would hitch)
            live.Tick += (s, e) =>
            {
                var interval = TimeSpan.FromSeconds(LiveInterval(LiveSeconds));
                if (live.Interval != interval) live.Interval = interval;
                if (IsVisible && Spectrum.ScreenIsOn && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront()) Refresh(); // (the second: Glass's own Apps grid / Mission Control, which Fullscreen() doesn't count)
            };
            Loaded += (s, e) =>
            {
                Root.Margin = new Thickness(RoundCorners ? Shadow : 0);
                sheen.CornerRadius = new CornerRadius(RoundCorners ? Radius : 0);
                ApplyLight();
                // The first glass is read right away, before anything of this window is on screen (only queued, it came
                // 200-420 ms late: menus showed their toggles before their glass). The queued read still refreshes it.
                if (backdrop.Background == null) CaptureNow(false);
                if (!CaptureOnce && !Fresh) QueueBackdrop();
                if (LiveSeconds > 0) { live.Interval = TimeSpan.FromSeconds(LiveInterval(LiveSeconds) + BackdropOffset); live.Start(); }
            };
            // (a glass read under a second ago, before it showed, is still right: a second read now, while it's on screen, has
            // to hide it from capture and wait on DWM twice, a ~47 ms stall of the whole screen, JankPerf)
            IsVisibleChanged += (s, e) => { if (IsVisible && IsLoaded && !CaptureOnce && !Fresh) QueueBackdrop(); };
            if (!watchingWallpaper)
            {
                watchingWallpaper = true; // (a new wallpaper: the live windows read their glass again now, not in 2 minutes)
                Microsoft.Win32.SystemEvents.UserPreferenceChanged += (s, e) =>
                {
                    if (e.Category != Microsoft.Win32.UserPreferenceCategory.Desktop) return;
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => { foreach (Window w in App.Wpf.Windows) { var g = w as GlassWindow; if (g != null && g.LiveSeconds > 0 && g.IsVisible) g.QueueBackdrop(); } }));
                };
            }

            MouseMove += (s, e) =>
            {
                if (!Highlights || Root.ActualWidth <= 0) return;
                Point p = e.GetPosition(Root);
                var c = new Point(p.X / Root.ActualWidth, p.Y / Math.Max(1, Root.ActualHeight));
                sheenBrush.Center = c;
                sheenBrush.GradientOrigin = c;
            };
            Closed += (s, e) => GlassColours.Stop(glass);
            Loaded += (s, e) => ApplyColour(false); // Settings > General "Glass colour"
            MouseEnter += (s, e) => { if (Highlights) Fade(sheen, 1, 220); };
            MouseLeave += (s, e) => Fade(sheen, 0, 380);
        }

        public static bool Highlights = true;

        // The Glass slider (Control Center): 0 = clear (no tint at all), 0.5 = as designed, 1 = tinted (0.35 darker)
        public static double Tint = Settings.Num("glass_tint", 0.5);
        public static bool Solid = Settings.On("solid_glass", false); // Reduce transparency (Settings > General): near-solid panels
        // The shader's blur follows the slider too: nearly clear at 0, as designed (3) at 0.5, frosted at 1. Thickness alone
        // barely showed: white glass over a white app looks the same at any setting
        public static double Blur { get { return Solid ? 3 : 0.5 + 5 * Tint; } }
        public static void Frost(LiquidEffect g)
        {
            var k = (System.Windows.Media.Media3D.Point4D)g.GetValue(LiquidEffect.LookProperty);
            if (k.Y != Blur) { k.Y = Blur; g.SetValue(LiquidEffect.LookProperty, k); }
        }

        public static double Mix(double milk)
        {
            if (Solid) return Theme.Light ? 0.9 : -0.88;
            if (Theme.Light) milk = Math.Abs(milk) + 0.42; // light appearance: milky white glass (dark text sits on it)
            return Tint <= 0.5 ? milk * Tint * 2 : milk + (Theme.Light ? 0.25 : -0.35) * (Tint - 0.5) * 2;
        }

        void ApplyLight()
        {
            var l = (System.Windows.Media.Media3D.Point4D)glass.GetValue(LiquidEffect.LightProperty);
            l.W = Readable(Mix(Milk), behind, Theme.Light);
            l.Z = Highlight;
            glass.SetValue(LiquidEffect.LightProperty, l);
            Frost(glass);
            if (softTint != null) // (re-coloured on every light/dark switch and slider move: picked once, the labels became unreadable)
            {
                double a = Solid ? 245 : 110 + 80 * Tint;
                if (!Solid && behind >= 0) // (the same rule for the plain tint: what's behind sets the least, the slider adds to it)
                {
                    double need = Math.Max(0, Math.Min(1, Theme.Light ? (0.8 - behind) / Math.Max(0.965 - behind, 0.01) : (behind - 0.3) / Math.Max(behind - 0.063, 0.01)));
                    a = 255 * (1 - (1 - need) * (1 - a / 255));
                }
                byte b = (byte)Math.Round(Math.Min(245, a));
                softTint.Background = new SolidColorBrush(GlassColours.Mix(Theme.Light ? Color.FromArgb(b, 246, 246, 248) : Color.FromArgb(b, 16, 16, 20), OwnTint ? null : GlassColours.For(ColourMenu, ColourApp)));
            }
        }

        // What's behind the glass (0 black .. 1 white: its bright parts, see Brightness); -1 until the first read
        double behind = -1;

        // The glass's milk (the shader: <0 multiplies what's behind by 1 + milk, >0 blends it toward white). Two layers, as
        // if stacked: the least that keeps text readable over what's behind (white text needs the glass at most ~0.3
        // bright in the dark look, dark text at least ~0.8 in the light look), then the slider's own thickness on top.
        // So the slider always changes it, and even at its minimum white pages don't wash the text out. (It used to take
        // the larger of the two: over bright apps the slider did nothing, and at 0 the rule was off entirely.)
        public static double Readable(double milk, double behind, bool light)
        {
            if (Solid || behind < 0) return milk;
            if (light)
            {
                double need = Math.Max(0, Math.Min(1, (0.8 - behind) / Math.Max(1 - behind, 0.01)));
                return need == 0 ? milk : Math.Min(0.92, 1 - (1 - need) * (1 - Math.Max(milk, 0))); // (darkened glass counts as clear here)
            }
            double dark = Math.Max(0, 1 - 0.3 / Math.Max(behind, 0.01));
            return dark == 0 ? milk : Math.Max(-0.92, -(1 - (1 - dark) * (1 + Math.Min(milk, 0)))); // (widgets' slightly light glass too)
        }

        // How bright the picture is where it's bright: the 80th percentile of its brightness (a white page with some text is
        // white; a mean would call it grey and leave white text on it hard to read).
        // Samples a grid (at most 48 rows x ~64 columns, one row copied at a time): a full copy of a big capture on every
        // backdrop read churned hundreds of MB and froze the UI thread after the readable-glass install
        public static double Brightness(BitmapSource bs)
        {
            int w = bs.PixelWidth, h = bs.PixelHeight;
            if (w <= 0 || h <= 0) return -1;
            int rows = Math.Min(h, 48), step = Math.Max(1, w / 64);
            var line = new int[w];
            var bins = new int[32];
            int n = 0;
            for (int r = 0; r < rows; r++)
            {
                bs.CopyPixels(new Int32Rect(0, (int)((r + 0.5) * h / rows), w, 1), line, w * 4, 0); // (Backdrop.Capture: Bgr32)
                for (int x = step / 2; x < w; x += step)
                {
                    int c = line[x];
                    int y = (((c >> 16) & 255) * 54 + ((c >> 8) & 255) * 183 + (c & 255) * 19) >> 8; // Rec. 709 luma, 0-255
                    bins[y >> 3]++; n++;
                }
            }
            int want = (int)(n * 0.8), seen = 0;
            for (int b = 0; b < 32; b++) { seen += bins[b]; if (seen > want) return (b * 8 + 4) / 255.0; }
            return 1;
        }

        // --shot self-check: white text over a white page with a few dark lines gets dark enough glass; dark wallpaper is
        // left alone; dark text in the light look gets milky enough glass over black; clear glass stays clear
        public static string ReadableCheck()
        {
            Func<int, int, BitmapSource> page = (bg, lines) =>
            {
                var px = new int[60 * 40];
                for (int i = 0; i < px.Length; i++) { int v = (i / 60) % 10 < lines ? 30 : bg; px[i] = (v << 16) | (v << 8) | v; }
                var b = BitmapSource.Create(60, 40, 96, 96, PixelFormats.Bgr32, null, px, 60 * 4); b.Freeze(); return b;
            };
            double t = Tint; bool solid = Solid;
            Tint = 1; Solid = false;
            try
            {
                double white = Brightness(page(250, 2)), dark = Brightness(page(40, 0));
                double onWhite = Readable(-0.47, white, false), onDark = Readable(-0.47, dark, false), lightOnBlack = Readable(0.7, 0.02, true);
                bool ok = white > 0.9 && dark < 0.2 && white * (1 + onWhite) <= 0.31 && Math.Abs(onDark + 0.47) < 1e-9 && lightOnBlack >= 0.79;
                // the slider still counts over a white page (thicker when it's higher), and at its minimum the text is readable
                ok &= Readable(-0.8, white, false) < Readable(-0.2, white, false) && white * (1 + Readable(0, white, false)) <= 0.31 && Readable(0, dark, false) == 0
                    && white * (1 + Readable(0.04, white, false)) <= 0.31 && Readable(0.04, dark, false) == 0.04; // (widgets: slightly light glass)
                return (ok ? "PASS" : "FAIL") + " readable glass: white page " + white.ToString("0.00") + " -> milk " + onWhite.ToString("0.00") + ", slider counts, minimum readable, dark wallpaper unchanged, light look over black " + lightOnBlack.ToString("0.00");
            }
            finally { Tint = t; Solid = solid; }
        }

        static DispatcherTimer saveTint;

        // Every open glass window (and the dock) follows the slider while it moves
        public static void SetTint(double t)
        {
            Tint = Math.Max(0, Math.Min(1, t));
            if (saveTint == null) { saveTint = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(600) }; saveTint.Tick += (s, e) => { saveTint.Stop(); Settings.Set("glass_tint", Tint); }; }
            saveTint.Stop(); saveTint.Start(); // saved once the slider rests, not on every pixel of a drag
            foreach (Window w in App.Wpf.Windows) { var g = w as GlassWindow; if (g != null && g.IsLoaded && (g.softTint == null || g.OwnTint)) g.ApplyLight(); } // (the full-screen views' ApplyLight runs in Recolour)
            if (App.Dock != null) App.Dock.ApplyTint();
            Recolour(false); // (the colour's strength follows the slider; a light/dark switch re-picks it)
        }

        // ---------------------------------------------------------- Settings > General "Glass colour" (GlassColours.cs)
        // Which colour this window's glass takes: ColourMenu = its menu bar menu ("battery", "wifi"…, set by Dropdown),
        // ColourApp = the app its menu or previews belong to (Dock). A window with a colour of its own (the Now Bar card) keeps it
        public string ColourMenu, ColourApp;
        protected virtual bool OwnTint { get { return false; } }

        static readonly bool hooked = Hook();
        static bool Hook() { GlassColours.Changed += () => Recolour(true); return true; }

        // Every glass surface takes the colour now (glide: a 250 ms crossfade, Settings > Animations "Glass colour")
        public static void Recolour(bool glide)
        {
            foreach (Window w in App.Wpf.Windows) { var g = w as GlassWindow; if (g != null && g.IsLoaded) g.ApplyColour(glide); }
            if (App.Dock != null) App.Dock.ApplyColour(glide);
            if (MenuBar.Current != null) MenuBar.Current.ApplyColour(glide);
        }

        public void ApplyColour(bool glide)
        {
            if (OwnTint) return;
            if (softTint != null) { ApplyLight(); return; } // (the full-screen views: their plain tint takes it)
            Color? c = GlassColours.For(ColourMenu, ColourApp);
            GlassTint(c ?? Colors.Black, c.HasValue ? GlassColours.Strength : 0, glide && Motion.Rich("glass_colour") ? Motion.Ms("glass_colour", 250) : 0);
        }

        // Width of the glass itself (the window is wider by the shadow margin on each side)
        public double GlassWidth { set { Width = value + 2 * Shadow; } }

        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            Handle = new WindowInteropHelper(this).Handle;
            Native.ToolStyle(Handle, NoActivate, ClickThrough);
            if (GpuSeeThrough) SeeThrough.Compose(Handle);
            if (FlatGlass)
            {
                // Full-screen windows (Apps grid, Mission Control): drawn by the GPU like any window (the CPU drawing 2880x1800 pixels per
                // scroll / glide frame ran at 6 fps), but they are kept hidden between openings and Closed after 2 minutes unused, so the driver's memory for them is let go then. No glass
                // shader and no mouse light over a whole screen: a plain tint over the blurred picture (macOS's Launchpad looks much the same)
                backdrop.Effect = null;
                sheen.Visibility = Visibility.Collapsed;
                softTint = new Border { IsHitTestVisible = false };
                frame.Children.Insert(1, softTint);
                ApplyLight();
            }
            if (PassOutside)
                HwndSource.FromHwnd(Handle).AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
                {
                    if (msg != 0x84 || !IsLoaded) return IntPtr.Zero; // WM_NCHITTEST
                    long v = l.ToInt64();
                    Point p = Root.PointFromScreen(new Point((short)(v & 0xFFFF), (short)((v >> 16) & 0xFFFF)));
                    if (HitArea.Contains(p)) return IntPtr.Zero;
                    handled = true;
                    return new IntPtr(-1); // HTTRANSPARENT: the window below (in Glass) gets it
                });
        }

        protected bool CustomShape; // the window moves its own glass shape (the Now Bar card's morph)

        // Big windows whose content animates over still glass (Settings): the glass, shader included, is drawn once into a
        // GPU texture and reused, so a page sliding over it doesn't run the shader again every frame. The cache is redrawn
        // when the glass itself changes (a new backdrop read, the slider, the colour)
        // (at the screen's own scale: a cache at 1x was drawn soft at 200%; it measured half the memory of the uncached glass)
        protected bool CacheGlass { set { if (value) Loaded += (s, e) => backdrop.CacheMode = new BitmapCache(Dpi) { SnapsToDevicePixels = true }; else backdrop.CacheMode = null; } }

        // Windows that animate (menus, the Now Bar card): drawn see-through by the GPU, not copied by the CPU every frame
        // (SeeThrough). Set in the constructor. Clicks: the window is trimmed to its glass and shadow.
        protected bool GpuSeeThrough { get { return !AllowsTransparency && !FlatGlass; } set { AllowsTransparency = !value; } }
        Int32Rect clipped;
        void ClipTo(Rect glass) { if (GpuSeeThrough) SeeThrough.Clip(Handle, Rect.Inflate(glass, Shadow, Shadow), Dpi, ref clipped); }
        protected bool FlatGlass; // full-screen, square windows only (Apps grid, Mission Control): see OnSourceInitialized
        protected string MotionArea = "windows"; // which switch in Settings > Animations its opening and closing follow (Motion.cs)
        Border softTint; // FlatGlass: the plain tint standing in for the glass shader
        protected bool CaptureOnce; // glass read once on opening and never again: no visible refresh
        protected double CaptureHeight; // CaptureOnce windows: read this tall (WPF units) so the window can grow without a re-read

        // Menus and the Now Bar card: clicks outside the glass itself (the see-through shadow edge, or the empty part
        // of a window bigger than its glass) go to Glass's windows underneath, i.e. the menu bar icons right next to
        // an open menu (the shadow edge overlapped them and swallowed the clicks)
        protected bool PassOutside;
        protected Point? GrowFrom; // a menu: where it grows from (0..1 of the window): its anchor, the click or the Dock icon
        protected virtual Rect HitArea { get { return new Rect(0, 0, Root.ActualWidth, Root.ActualHeight); } }

        // The glass shape at r (in Root's coordinates) with corner radius, for windows that animate it themselves
        // cut: the window's shape follows too (a morph cuts it once to the space it moves through, see CutTo, then only at the end:
        // a new window region every frame made Windows redraw the window's frame each time)
        protected void PlaceGlassAt(Rect r, double radius, bool cut = true)
        {
            // (called from Loaded, the shadow margin isn't laid out yet: the glass landed 26 px up-left of a banner's text)
            if (!Root.IsMeasureValid || !Root.IsArrangeValid) UpdateLayout();
            Point at = Root.TranslatePoint(new Point(0, 0), frame);
            var shape = new Rect(at.X + r.X, at.Y + r.Y, Math.Max(1, r.Width), Math.Max(1, r.Height));
            glass.Place(frame.ActualWidth, frame.ActualHeight, shape, radius, true);
            if (cut) ClipTo(shape);
            if (sheen.Clip != sheenClip) sheen.Clip = sheenClip; // (the hover light stays on the glass: over the whole window it lit a box over the tray island)
            sheenClip.Rect = r; sheenClip.RadiusX = sheenClip.RadiusY = radius;
        }
        readonly RectangleGeometry sheenClip = new RectangleGeometry();

        // The window's shape to r (Root's coordinates) and its shadow: a morph's whole path, once before it starts
        protected void CutTo(Rect r)
        {
            if (!Root.IsMeasureValid || !Root.IsArrangeValid) UpdateLayout();
            Point at = Root.TranslatePoint(new Point(0, 0), frame);
            ClipTo(new Rect(at.X + r.X, at.Y + r.Y, Math.Max(1, r.Width), Math.Max(1, r.Height)));
        }

        void PlaceGlass()
        {
            if (CustomShape || ActualWidth <= 0 || Root.ActualWidth <= 0) return;
            Point at = Root.TranslatePoint(new Point(0, 0), frame);
            var shape = new Rect(at, new Size(Root.ActualWidth, Root.ActualHeight));
            glass.Place(frame.ActualWidth, frame.ActualHeight, shape, RoundCorners ? Radius : 0, RoundCorners);
            ClipTo(shape);
        }

        // No app window overlaps this one anywhere (widgets sit under every app, so even a corner of a window
        // would end up copied into the glass; checking only the middle let that happen)
        bool OnTop()
        {
            RECT r;
            return Native.GetWindowRect(Handle, out r) && !Dock.Covered(r);
        }

        // How often a live window (a widget) re-reads its glass: each read stalls the whole screen for a frame (~47 ms, JankPerf),
        // so every 5 s per widget was a hitch every second or so in every animation. An animated wallpaper (Wallpaper
        // Engine, Lively) changes behind them: 30 s; a still one: 2 minutes, and at once when the wallpaper changes
        static double LiveInterval(double wanted)
        {
            if (DateTime.UtcNow - wallpaperCheckedAt > TimeSpan.FromSeconds(30)) // (one process scan, on the ThreadPool: this runs in widget timers)
            {
                wallpaperCheckedAt = DateTime.UtcNow;
                System.Threading.ThreadPool.QueueUserWorkItem(_ =>
                {
                    try
                    {
                        var names = new HashSet<string>(new[] { "wallpaper32", "wallpaper64", "Lively", "livelywpf" }, StringComparer.OrdinalIgnoreCase);
                        bool any = false;
                        foreach (var x in Process.GetProcesses()) { try { if (names.Contains(x.ProcessName)) any = true; } catch { } x.Dispose(); }
                        movingWallpaper = any;
                    }
                    catch (Exception e) { Log.Write("wallpaper scan: " + e.GetType().Name); }
                });
            }
            return Math.Max(wanted, movingWallpaper ? 30 : 120);
        }
        static DateTime wallpaperCheckedAt = DateTime.MinValue;
        static bool movingWallpaper, watchingWallpaper;

        DateTime openingUntil;
        protected Brush BackdropFill { get { return backdrop.Background; } set { backdrop.Background = value; } }

        DateTime readAt = DateTime.MinValue; // when UseBackdrop last had a picture
        Rect readFor = Rect.Empty;           // the window's place then (WPF units)
        int backdropGeneration;
        protected virtual bool BackdropUpdatesAllowed { get { return true; } }

        protected void ReleaseBackdrop()
        {
            backdropGeneration++;
            resized.Stop();
            readAt = DateTime.MinValue;
            readFor = Rect.Empty;
            if (backdrop.Background is ImageBrush) backdrop.Background = Theme.Bar;
            if (Background is ImageBrush) Background = Theme.Bar;
        }
        bool Fresh
        {
            get
            {
                if (DateTime.UtcNow - readAt >= TimeSpan.FromSeconds(1) || readFor.IsEmpty) return false;
                return Math.Abs(readFor.X - Left) < 1 && Math.Abs(readFor.Y - Top) < 1 && Math.Abs(readFor.Width - Width) < 1 && Math.Abs(readFor.Height - Height) < 1; // (NaN, not placed yet: false)
            }
        }

        // For windows that open often (warm and spare menus): the glass for where the window is about to be is read on a pool
        // thread, then then() runs on the UI thread (also when the read failed). Nothing is hidden from capture and nothing
        // waits on DWM, so the window must not be on screen at that spot yet: hidden, or parked off-screen, where moving it
        // in is the whole opening (no ShowWindow, which redraws a GPU window from scratch: ~24 ms). at: the window's rect to
        // be, in WPF units (Left, Top, Width, Height). The UI thread's part: well under a millisecond (Refresh on a hidden
        // window read it right there: ~11 ms).
        public void ReadGlassFor(Rect at, Action then, Func<bool> stillCurrent = null)
        {
            // A newly mounted window must finish its first layout before moving on screen.
            var priority = IsLoaded ? DispatcherPriority.Normal : DispatcherPriority.Loaded;
            double dpi = Dpi;
            int soften = Soften;
            var r = new RECT { Left = (int)Math.Round(at.X * dpi), Top = (int)Math.Round(at.Y * dpi), Right = (int)Math.Round(at.Right * dpi), Bottom = (int)Math.Round(at.Bottom * dpi) };
            int height = CaptureOnce && CaptureHeight > 0 ? Math.Max(r.Height, (int)Math.Ceiling(CaptureHeight * dpi)) : r.Height;
            var rect = new Int32Rect(r.Left, r.Top, r.Width, height);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                BitmapSource bs = Backdrop.Capture(IntPtr.Zero, rect, false, soften);
                Dispatcher.BeginInvoke(priority, new Action(() =>
                {
                    if (stillCurrent != null && !stillCurrent()) return;
                    if (bs != null && IsLoaded) { UseBackdrop(bs, r, height, dpi); readFor = at; }
                    if (then != null) then();
                }));
            });
        }
        protected void QueueBackdrop()
        {
            if (!BackdropUpdatesAllowed) return;
            // FlatGlass windows (Apps grid, Mission Control): a picture read less than a second ago is fresh enough; a second read mid-opening was a visible hitch
            if (FlatGlass && DateTime.UtcNow - readAt < TimeSpan.FromSeconds(1)) return;
            resized.Stop();
            resized.Interval = TimeSpan.FromMilliseconds(Math.Max(200, (openingUntil - DateTime.UtcNow).TotalMilliseconds));
            resized.Start();
        }

        // Re-reads what's behind the window (on show, after resizing, and every LiveSeconds for widgets)
        public void Refresh()
        {
            if (Handle == IntPtr.Zero || !BackdropUpdatesAllowed) return;
            if (DateTime.UtcNow < openingUntil) { QueueBackdrop(); return; }
            // Widgets (LiveSeconds) keep their last clean glass while an app window overlaps them (first capture excepted)
            if (LiveSeconds > 0 && backdrop.Background != null && !OnTop()) return;
            CaptureNow(IsVisible);
        }

        void CaptureNow(bool visible)
        {
            RECT r;
            if (Handle == IntPtr.Zero || !Native.GetWindowRect(Handle, out r)) return;
            double dpi = Dpi;
            int height = CaptureOnce && CaptureHeight > 0 ? Math.Max(r.Height, (int)Math.Ceiling(CaptureHeight * dpi)) : r.Height;
            var rect = new Int32Rect(r.Left, r.Top, r.Width, height);
            if (!visible) { UseBackdrop(Backdrop.Capture(Handle, rect, false, Soften), r, height, dpi); return; } // (before it shows: at once)
            int capture = backdropGeneration;
            Backdrop.CaptureLater(Handle, rect, Soften, Dispatcher, bs =>
            {
                if (IsLoaded && IsVisible && BackdropUpdatesAllowed && capture == backdropGeneration)
                    UseBackdrop(bs, r, height, dpi);
            });
        }

        void UseBackdrop(BitmapSource bs, RECT r, int height, double dpi)
        {
            if (bs != null)
            {
                readAt = DateTime.UtcNow;
                readFor = new Rect(r.Left / dpi, r.Top / dpi, r.Width / dpi, r.Height / dpi);
                var brush = new ImageBrush(bs) { Stretch = Stretch.Fill };
                if (CaptureOnce) { brush.ViewportUnits = BrushMappingMode.Absolute; brush.Viewport = new Rect(0, 0, r.Width / dpi, height / dpi); brush.TileMode = TileMode.None; brush.AlignmentY = AlignmentY.Top; } // (pinned to the screen spot it came from, whatever the window's size)
                RenderOptions.SetBitmapScalingMode(brush, BitmapScalingMode.Linear); brush.Freeze(); backdrop.Background = brush; if (FlatGlass) Background = brush; // a solid window fades in over the blurred screen, not black
                double was = behind;
                if (!Solid) try { behind = Brightness(bs); } catch (Exception e) { Log.Write(e); } // (only read when the glass can adapt)
                if (Math.Abs(behind - was) > 0.03) ApplyLight(); // (darker or lighter glass for what's behind now; same as before: no redraw)
            }
            PlaceGlass();
        }

        // Spring in: the glass grows from a little smaller and fades in. Settings > Animations: off = at once; the picked look
        // for menus (scale + fade from the top edge) and Spotlight (scale in); Classic (the b23 spring) otherwise
        public void SpringIn(double from)
        {
            openingUntil = DateTime.UtcNow.AddMilliseconds(420);
            if (!CaptureOnce) QueueBackdrop();
            Settle();
            if (FlatGlass || !Motion.On(MotionArea)) return; // (a full-screen window shows at once: fading or zooming a 2880x1800 tree needs screen-sized offscreen surfaces and dropped frames)
            if (Motion.Rich(MotionArea) && MotionArea == "menus") { ScaleIn(0.92, true, Motion.Ms("menus", 180), GrowFrom); return; }
            if (Motion.Rich(MotionArea) && MotionArea == "spotlight") { ScaleIn(0.96, false, Motion.Ms("spotlight", 160)); return; }
            if (Motion.Rich(MotionArea) && MotionArea == "nc_open") // Notification Center: in from the right, rows following; 2nd: from its corner
            {
                if (Motion.Style("nc_open") == 1) { ScaleIn(0.6, true, Motion.Ms("nc_open", 320), new Point(1, 0), Motion.EmphasizedDecelerate); return; }
                slide.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(Math.Max(60, Width), 0, TimeSpan.FromMilliseconds(Motion.Ms("nc_open", 380))) { EasingFunction = Motion.EmphasizedDecelerate });
                Motion.Stagger(Rows(), "nc_open", 14, 300, 60, 120);
                return;
            }
            frame.Opacity = 0;
            scale.ScaleX = scale.ScaleY = from;
            var grow = new DoubleAnimation(from, 1, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Spring() };
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(160)));
        }

        // At rest, no animation holding anything (a window shown again after an animated close started from where that left it)
        void Settle()
        {
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, null); scale.BeginAnimation(ScaleTransform.ScaleYProperty, null);
            slide.BeginAnimation(TranslateTransform.YProperty, null); slide.Y = 0;
            slide.BeginAnimation(TranslateTransform.XProperty, null); slide.X = 0;
            frame.BeginAnimation(OpacityProperty, null);
            scale.ScaleX = scale.ScaleY = 1; frame.Opacity = 1;
        }

        void ScaleIn(double from, bool top, int ms, Point? origin = null, IEasingFunction ease = null)
        {
            frame.RenderTransformOrigin = origin ?? new Point(0.5, top ? 0 : 0.5);
            var grow = new DoubleAnimation(from, 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease ?? Motion.Standard };
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease ?? Motion.Standard });
        }

        // Widgets appearing: one after another (delayMs), rising 12 px and fading in, 380 ms (2nd: growing from 0.85, bouncy)
        public void Enter(string id, int delayMs)
        {
            Settle();
            int t = Motion.Ms(id, 380), wait = Motion.Ms(id, delayMs);
            frame.BeginAnimation(OpacityProperty, Motion.Held(0, 1, wait, t, Motion.EmphasizedDecelerate));
            if (Motion.Style(id) == 1)
            {
                frame.RenderTransformOrigin = new Point(0.5, 0.5);
                var grow = Motion.Held(0.85, 1, wait, t, Motion.Bouncy(380));
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
                scale.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
            }
            else slide.BeginAnimation(TranslateTransform.YProperty, Motion.Held(12, 0, wait, t, Motion.EmphasizedDecelerate));
        }

        // Shrinks from `from` into place toward origin, after wait ms (the screenshot thumbnail, after its flash)
        public void Shrink(double from, Point origin, int wait, int ms)
        {
            QueueBackdrop();
            Settle();
            frame.RenderTransformOrigin = origin;
            var a = Motion.Held(from, 1, wait, ms, Motion.Standard);
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, a);
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, a);
        }

        // Rises px into place and fades in (the brightness HUD)
        public void Rise(double px, string id, int ms)
        {
            openingUntil = DateTime.UtcNow.AddMilliseconds(ms + 60);
            QueueBackdrop();
            Settle();
            var d = TimeSpan.FromMilliseconds(Motion.Ms(id, ms));
            slide.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(px, 0, d) { EasingFunction = Motion.EmphasizedDecelerate });
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, d) { EasingFunction = Motion.EmphasizedDecelerate });
        }

        // The rows a window's opening can stagger (Notification Center: Dropdown); none by default
        protected virtual IEnumerable<UIElement> Rows() { return new UIElement[0]; }

        void ScaleOut(double to, int ms, Action done)
        {
            var shrink = new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate };
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, shrink);
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, shrink);
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate };
            fade.Completed += (s, e) => { if (done != null) done(); };
            frame.BeginAnimation(OpacityProperty, fade);
        }

        // A FLIP morph between a small shape on screen (the menu bar's right island: rect in screen DIPs) and this window's
        // glass: X and Y scale apart, about the one point that keeps the glass's corner on the shape's corner, so the glass
        // starts exactly over the shape and grows into place (MorphFrom), or shrinks back onto it (MorphTo). Transforms and
        // opacity only; a morph window's own per-frame glass height goes on underneath (Dropdown.Shape)
        public void MorphFrom(Rect screenRectDips, int ms)
        {
            openingUntil = DateTime.UtcNow.AddMilliseconds(ms + 60);
            Settle();
            double sx, sy;
            if (!MorphOrigin(screenRectDips, out sx, out sy)) { ScaleIn(0.92, true, ms); return; }
            var d = TimeSpan.FromMilliseconds(ms);
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(sx, 1, d) { EasingFunction = Motion.EmphasizedDecelerate });
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(sy, 1, d) { EasingFunction = Motion.EmphasizedDecelerate });
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0.35, 1, TimeSpan.FromMilliseconds(ms * 0.6)) { EasingFunction = Motion.Decelerate }); // (starts as solid as the island, not from nothing)
        }

        public void MorphTo(Rect screenRectDips, int ms, Action done)
        {
            double sx, sy;
            if (!MorphOrigin(screenRectDips, out sx, out sy)) { ScaleOut(0.92, ms, done); return; }
            var d = TimeSpan.FromMilliseconds(ms);
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(sx, d) { EasingFunction = Motion.Accelerate });
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(sy, d) { EasingFunction = Motion.Accelerate });
            var fade = new DoubleAnimation(0, d) { EasingFunction = Motion.Accelerate };
            fade.Completed += (s, e) => { if (done != null) done(); };
            frame.BeginAnimation(OpacityProperty, fade);
        }

        // The scales that make the glass the shape's size, and the transform origin that puts it on the shape. False when
        // there's nothing to measure yet (then a plain spring is used)
        bool MorphOrigin(Rect target, out double sx, out double sy)
        {
            sx = sy = 1;
            if (target.IsEmpty || frame.ActualWidth <= 0 || frame.ActualHeight <= 0 || Root.ActualWidth <= 0 || Root.ActualHeight <= 0) return false;
            Point g = Root.TranslatePoint(new Point(0, 0), frame);
            sx = Math.Max(0.05, target.Width / Root.ActualWidth);
            sy = Math.Max(0.05, target.Height / Root.ActualHeight);
            double ix = target.X - Left, iy = target.Y - Top; // (the shape's corner in the window)
            // p' = o + s (p - o): the glass corner g lands on i when o = (i - s g) / (1 - s)
            double ox = Math.Abs(1 - sx) < 0.01 ? g.X : (ix - sx * g.X) / (1 - sx);
            double oy = Math.Abs(1 - sy) < 0.01 ? g.Y : (iy - sy * g.Y) / (1 - sy);
            frame.RenderTransformOrigin = new Point(ox / frame.ActualWidth, oy / frame.ActualHeight);
            return true;
        }

        // Self-check (no window shown): the origin puts the glass's corner on the shape's corner at the start scale
        public static string MorphCheck()
        {
            double gx = 26, gy = 26, gw = 360, gh = 500, fw = gw + 52, fh = gh + 52, left = 1000, top = 40;
            var target = new Rect(1200, 4, 180, 26);
            double sx = target.Width / gw, sy = target.Height / gh;
            double ox = (target.X - left - sx * gx) / (1 - sx), oy = (target.Y - top - sy * gy) / (1 - sy);
            double px = ox + sx * (gx - ox) + left, py = oy + sy * (gy - oy) + top; // where the glass corner lands
            double ex = ox + sx * (gx + gw - ox) + left, ey = oy + sy * (gy + gh - oy) + top; // and its far corner
            bool ok = Math.Abs(px - target.X) < 0.01 && Math.Abs(py - target.Y) < 0.01 && Math.Abs(ex - target.Right) < 0.01 && Math.Abs(ey - target.Bottom) < 0.01 && fw > 0 && fh > 0;
            return (ok ? "PASS" : "FAIL") + " glass morph: the window's glass starts exactly over the island";
        }

        // Notification banners (the picked look): spring down from just above (450 ms, bouncy 158 / 17.6), back up and out in 250 ms
        public void SlideIn(double from)
        {
            openingUntil = DateTime.UtcNow.AddMilliseconds(480);
            QueueBackdrop();
            Settle();
            int ms = Motion.Ms("banner", 450);
            slide.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(from, 0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Bouncy(450) });
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(Motion.Ms("banner", Motion.Fast))) { EasingFunction = Motion.Decelerate });
        }

        public void SlideOut(double to, Action done)
        {
            int ms = Motion.Ms("banner", 250);
            slide.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate });
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate };
            fade.Completed += (s, e) => { if (done != null) done(); };
            frame.BeginAnimation(OpacityProperty, fade);
        }

        public void SpringOut(double to, Action done)
        {
            if (FlatGlass || !Motion.On(MotionArea)) { if (done != null) done(); return; } // (see SpringIn)
            if (Motion.Rich(MotionArea) && MotionArea == "menus") { ScaleOut(0.92, Motion.Ms("menus", 120), done); return; }
            if (Motion.Rich(MotionArea) && MotionArea == "spotlight") { ScaleOut(0.96, Motion.Ms("spotlight", 110), done); return; }
            if (Motion.Rich(MotionArea) && MotionArea == "nc_open") { ScaleOut(0.92, Motion.Ms("nc_open", 150), done); return; }
            // (iPhone style: a small swell first, then it shrinks away)
            var shrink = Theme.IPhone && !Theme.ReduceMotion ? new DoubleAnimation(1, to - 0.04, TimeSpan.FromMilliseconds(210)) { EasingFunction = new BackEase { EasingMode = EasingMode.EaseIn, Amplitude = 0.35 } }
                                      : new DoubleAnimation(1, to, TimeSpan.FromMilliseconds(150)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
            var fade = new DoubleAnimation(frame.Opacity, 0, TimeSpan.FromMilliseconds(Theme.IPhone ? 190 : 140));
            fade.Completed += (s, e) => { if (done != null) done(); };
            {
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, shrink);
                scale.BeginAnimation(ScaleTransform.ScaleYProperty, shrink);
            }
            frame.BeginAnimation(OpacityProperty, fade);
        }

        // iPhone style: grows down out of the menu bar's island (top centre), and goes back up into it
        public void DropIn()
        {
            openingUntil = DateTime.UtcNow.AddMilliseconds(480);
            QueueBackdrop();
            Settle();
            if (!Motion.On(MotionArea)) return;
            frame.RenderTransformOrigin = new Point(0.5, 0);
            frame.Opacity = 0;
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.35, 1, TimeSpan.FromMilliseconds(480)) { EasingFunction = new Spring() });
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.15, 1, TimeSpan.FromMilliseconds(480)) { EasingFunction = new Spring() });
            frame.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)));
        }

        public void LiftOut(Action done)
        {
            if (!Motion.On(MotionArea)) { if (done != null) done(); return; }
            frame.RenderTransformOrigin = new Point(0.5, 0);
            var ease = new CubicEase { EasingMode = EasingMode.EaseIn };
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.4, TimeSpan.FromMilliseconds(220)) { EasingFunction = ease });
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.2, TimeSpan.FromMilliseconds(220)) { EasingFunction = ease });
            var fade = new DoubleAnimation(frame.Opacity, 0, TimeSpan.FromMilliseconds(200));
            fade.Completed += (s, e) => { if (done != null) done(); };
            frame.BeginAnimation(OpacityProperty, fade);
        }

        // iPhone style: the glass washed with a colour (the Now Bar card takes its activity's); a change glides
        protected void GlassTint(Color c, double strength, int ms = 450)
        {
            GlassColours.Glide(glass, LiquidEffect.TintProperty, new System.Windows.Media.Media3D.Point4D(c.R / 255.0, c.G / 255.0, c.B / 255.0, strength), ms); // (ms <= 0: at once)
        }

        public static void Fade(UIElement e, double to, int ms)
        {
            e.BeginAnimation(OpacityProperty, new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new QuadraticEase() });
        }

        // Physical pixels per WPF unit
        public double Dpi
        {
            get
            {
                var src = PresentationSource.FromVisual(this);
                return src != null ? src.CompositionTarget.TransformToDevice.M11 : Glass.App.SystemDpi;
            }
        }
    }

    // ---------------------------------------------------------------- icons

    public static class Icons
    {
        static readonly Dictionary<string, ImageSource> cache = new Dictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase);
        static long cachedBytes;
        static readonly Guid ImageFactoryId = new Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b");

        // An icon for a file, folder or "shell:AppsFolder\<id>", at px physical pixels; null if none
        public static ImageSource Get(string parsingName, int px)
        {
            if (string.IsNullOrEmpty(parsingName)) return null;
            string key = parsingName + "|" + px;
            ImageSource img;
            if (cache.TryGetValue(key, out img)) return img;
            img = Load(parsingName, px);
            var bmp = img as BitmapSource;
            long size = bmp != null ? (long)bmp.PixelWidth * bmp.PixelHeight * 4 : 0;
            if (cache.Count > 300 || cachedBytes + size > 32L << 20) { cache.Clear(); cachedBytes = 0; } // Spotlight file results would otherwise pile up forever; 256 px icons are 256 KB each
            cache[key] = img;
            cachedBytes += size;
            return img;
        }

        // Uncached: for icons that change (the Recycle Bin's full / empty picture)
        public static ImageSource Load(string name, int px)
        {
            IShellItemImageFactory f = null;
            IntPtr hbm = IntPtr.Zero;
            try
            {
                Native.SHCreateItemFromParsingName(name, IntPtr.Zero, ImageFactoryId, out f);
                if (f.GetImage(new SIZE { cx = px, cy = px }, 0x4 | 0x1, out hbm) != 0 || hbm == IntPtr.Zero) // ICONONLY | BIGGERSIZEOK
                    return null;
                var bm = new Native.BITMAP();
                Native.GetObject(hbm, Marshal.SizeOf(typeof(Native.BITMAP)), ref bm);
                int w = bm.bmWidth, h = Math.Abs(bm.bmHeight);
                var bi = new Native.BITMAPINFOHEADER { biSize = Marshal.SizeOf(typeof(Native.BITMAPINFOHEADER)), biWidth = w, biHeight = -h, biPlanes = 1, biBitCount = 32 };
                var bits = new byte[w * h * 4];
                IntPtr dc = Native.GetDC(IntPtr.Zero);
                try { Native.GetDIBits(dc, hbm, 0, h, bits, ref bi, 0); }
                finally { Native.ReleaseDC(IntPtr.Zero, dc); }
                var src = BitmapSource.Create(w, h, 96, 96, PixelFormats.Pbgra32, null, bits, w * 4);
                src.Freeze();
                return src;
            }
            catch { return null; }
            finally
            {
                if (hbm != IntPtr.Zero) Native.DeleteObject(hbm);
                if (f != null) Marshal.ReleaseComObject(f);
            }
        }
    }

    // ---------------------------------------------------------------- installed apps

    public class AppEntry
    {
        public string Name, Id;     // Id = the AppsFolder parsing name (an AUMID or a path)
        public string Exe;          // resolved .exe for desktop apps, if known
        public string Aumid;        // packaged (Store) apps
        public bool Tool;           // Windows admin tools and vendor utilities: in Spotlight, not in the Apps grid
        public ImageSource Icon;    // set for dock items made from a window (a Chrome profile's badged icon)
        public string Parsing { get { return "shell:AppsFolder\\" + Id; } }
        public bool Matches(string exe, string aumid)
        {
            if (aumid != null && Aumid != null && string.Equals(aumid, Aumid, StringComparison.OrdinalIgnoreCase)) return true;
            if (aumid != null && string.Equals(aumid, Id, StringComparison.OrdinalIgnoreCase)) return true; // desktop apps with their own ID, like Chrome
            return exe != null && Exe != null && string.Equals(exe, Exe, StringComparison.OrdinalIgnoreCase);
        }
    }

    public static class Catalog
    {
        public static List<AppEntry> Apps = new List<AppEntry>();
        public static event Action Loaded;
        // Not apps at all: documents and links that installers drop into Start
        static readonly string[] Junk = { "uninstall", "readme", "read me", "release notes", "website", "documentation", "license", "manual", "changelog", "tutorial", "crack", "keygen" };
        static readonly string[] DocExt = { ".txt", ".nfo", ".pdf", ".htm", ".html", ".url", ".chm", ".rtf", ".ini", ".log", ".md", ".doc", ".docx" };
        // Things nobody opens from a Mac-style app grid (Spotlight still finds them)
        static readonly string[] ToolWords = { "bug report", "install manager", "software update", "privacy view", "updater", "diagnostic", "driver",
            "(32-bit", "(64-bit", "repair", "setup", "help", "support", "feedback", "get started", "tips", "safe mode", "debug",
            "reset", "skinned", "kernel", "preferences", "health check", "control panel", "audio console", "back up", "backup", "shared albums" };
        static readonly HashSet<string> ToolNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            "Character Map", "Component Services", "Computer Management", "Control Panel", "Defragment and Optimise Drives", "Defragment and Optimize Drives",
            "Disk Clean-up", "Disk Cleanup", "Event Viewer", "iSCSI Initiator", "Local Security Policy", "ODBC Data Sources (32-bit)", "ODBC Data Sources (64-bit)",
            "Performance Monitor", "Print Management", "Recovery Drive", "Registry Editor", "Resource Monitor", "Services", "System Configuration",
            "System Information", "Task Scheduler", "Windows Fax and Scan", "Windows Memory Diagnostic", "Windows PowerShell ISE", "Windows PowerShell ISE (x86)",
            "Windows PowerShell (x86)", "Windows Media Player Legacy", "XPS Viewer", "Steps Recorder", "Quick Assist", "Remote Desktop Connection",
            "On-Screen Keyboard", "Magnifier", "Narrator", "Windows Speech Recognition", "Math Input Panel", "WordPad", "Command Prompt", "Windows PowerShell",
            "Click to Do", "Family", "Windows Backup", "Windows Tools", "Dev Home", "AltServer", "Alternative A2DP Driver", "Live captions",
            "Voice access", "Windows Security", "Phone Link", "Media Player Legacy", "Run", "sharemouse.exe", "Git CMD", "Git GUI", "Power Automate",
            "TranslucentTB", "Nilesoft Shell", "QuickLook", "LGHUB", "Lightshot", "Microsoft Defender", "MyASUS", "iloader", "Sticky Notes",
            "Office Language Preferences", "Game Bar", "XBOX Game Bar"
        };

        static readonly Dictionary<string, Guid> Folders = new Dictionary<string, Guid>(StringComparer.OrdinalIgnoreCase)
        {
            { "{6D809377-6AF0-444B-8957-A3773F02200E}", new Guid("6D809377-6AF0-444B-8957-A3773F02200E") }, // Program Files
            { "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", new Guid("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E") }, // Program Files (x86)
            { "{F38BF404-1D43-42F2-9305-67DE0B28FC23}", new Guid("F38BF404-1D43-42F2-9305-67DE0B28FC23") }, // Windows
            { "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", new Guid("1AC14E77-02E7-4E5D-B744-2EB1AE5198B7") }, // System32
            { "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}", new Guid("F1B32785-6FBA-4FCF-9D55-7B8E7F157091") }, // LocalAppData
            { "{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}", new Guid("3EB685DB-65F9-4CF6-A03A-E3EF65729F3D") }, // RoamingAppData
            { "{5E6C858F-0E22-4760-9AFE-EA3317B67173}", new Guid("5E6C858F-0E22-4760-9AFE-EA3317B67173") }, // UserProfiles
        };

        // Reads Start's full app list (desktop and Store apps) on a background STA thread
        static DateTime loadedAt = DateTime.MaxValue; // MaxValue while a load runs
        // Apps installed or removed since: the list is read again when Spotlight or the Apps grid opens (at most every 5 minutes)
        public static void Freshen() { if (loadedAt != DateTime.MaxValue && (DateTime.UtcNow - loadedAt).TotalMinutes > 5) LoadAsync(App.Wpf.Dispatcher); }

        public static void LoadAsync(Dispatcher ui)
        {
            loadedAt = DateTime.MaxValue;
            var t = new Thread(() =>
            {
                var list = new List<AppEntry>();
                try
                {
                    Type shellType = Type.GetTypeFromProgID("Shell.Application");
                    dynamic shell = Activator.CreateInstance(shellType);
                    dynamic folder = shell.NameSpace("shell:::{4234d49b-0245-4df3-b780-3893943456e1}");
                    foreach (dynamic item in folder.Items())
                    {
                        string name = item.Name, id = item.Path;
                        if (string.IsNullOrEmpty(name) || string.IsNullOrEmpty(id)) continue;
                        string lower = name.ToLowerInvariant();
                        if (Junk.Any(j => lower.Contains(j)) || lower.StartsWith("=") || id.StartsWith("http", StringComparison.OrdinalIgnoreCase)) continue;
                        string ext = Path.GetExtension(id).ToLowerInvariant();
                        if (DocExt.Contains(ext)) continue;
                        var app = new AppEntry { Name = name, Id = id };
                        if (id.Contains("!")) app.Aumid = id;
                        // File Explorer's Start entry has no exe and its windows no app ID: match them by explorer.exe
                        else if (id == "Microsoft.Windows.Explorer") app.Exe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
                        else
                        {
                            app.Exe = ResolveExe(id);
                            if (app.Exe == null)
                            {
                                try { string target = item.ExtendedProperty("System.Link.TargetParsingPath") as string; if (target != null) app.Exe = ResolveExe(target); }
                                catch { }
                            }
                            // Left behind by an uninstalled app (the shortcut's .exe is gone): hidden, the shortcut itself is kept.
                            // shortcut: a game on an unplugged drive is hidden too until the drive is back
                            if (app.Exe == null && id.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && Path.IsPathRooted(id) && !File.Exists(id)) continue;
                        }
                        string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
                        app.Tool = ToolNames.Contains(name) || ToolWords.Any(w => lower.Contains(w)) || ext == ".msc" || ext == ".cpl"
                            || (app.Exe != null && app.Exe.StartsWith(winDir, StringComparison.OrdinalIgnoreCase) && !lower.Contains("explorer"));
                        list.Add(app);
                    }
                    Marshal.ReleaseComObject(shell);
                }
                catch (Exception e) { Log.Write(e); }
                list = list.GroupBy(a => a.Name, StringComparer.OrdinalIgnoreCase).Select(g => g.First())
                    .OrderBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
                ui.BeginInvoke(new Action(() => { Apps = list; loadedAt = DateTime.UtcNow; if (Loaded != null) Loaded(); }));
            });
            t.SetApartmentState(ApartmentState.STA);
            t.IsBackground = true;
            t.Start();
        }

        static string ResolveExe(string id)
        {
            try
            {
                if (id.StartsWith("{"))
                {
                    int i = id.IndexOf('}');
                    Guid g;
                    if (i > 0 && Folders.TryGetValue(id.Substring(0, i + 1), out g))
                    {
                        string root = Native.KnownFolder(g);
                        if (root != null) id = Path.Combine(root, id.Substring(i + 2));
                    }
                }
                if (id.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && File.Exists(id)) return Path.GetFullPath(id);
            }
            catch { }
            return null;
        }

        public static AppEntry Find(string exe, string aumid)
        {
            foreach (AppEntry a in Apps) if (a.Matches(exe, aumid)) return a;
            return null;
        }

        public static AppEntry ById(string id)
        {
            foreach (AppEntry a in Apps) if (string.Equals(a.Id, id, StringComparison.OrdinalIgnoreCase)) return a;
            return null;
        }

        public static void Launch(AppEntry a)
        {
            Usage.Bump(a.Id);
            IntPtr hidden = Dock.TuckedWindow(a);
            if (hidden != IntPtr.Zero) { Dock.activate(hidden, true); return; } // (hidden to its tray: shown the tray's way, never a second copy)
            Open("shell:AppsFolder\\" + a.Id);
        }

        // Opens through Explorer so the app starts as a normal user, outside Glass's process tree
        public static void Open(string target)
        {
            try { Process.Start(new ProcessStartInfo("explorer.exe", "\"" + target + "\"") { UseShellExecute = true }); }
            catch (Exception e) { Log.Write(e); }
        }
    }

    // How often each app/file is opened from Glass, so Spotlight ranks favourites first
    public static class Usage
    {
        static Dictionary<string, int> counts;
        static void Load()
        {
            counts = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            foreach (string part in Settings.Get("usage", "").Split('|'))
            {
                int i = part.LastIndexOf('*'); int n;
                if (i > 0 && int.TryParse(part.Substring(i + 1), out n)) counts[part.Substring(0, i)] = n;
            }
        }
        public static int Of(string id) { if (counts == null) Load(); int n; return counts.TryGetValue(id, out n) ? n : 0; }
        public static void Bump(string id)
        {
            if (counts == null) Load();
            counts[id] = Of(id) + 1;
            Recents.Touch(id);
            Settings.Set("usage", string.Join("|", counts.OrderByDescending(k => k.Value).Take(300).Select(k => k.Key.Replace("|", "") + "*" + k.Value)));
        }
    }

    // ---------------------------------------------------------------- open windows

    public class AppWindow
    {
        public IntPtr Handle;
        public string Exe, Aumid, Title;
        public bool Minimized;
        public int Pid; // the app's process (a Store app's own, not its frame host's); 0: not known
        public bool Hidden; // hidden by its app (to the tray) rather than minimized; only the dock keeps these (Dock.KeepHidden)
    }

    public static class Windows
    {
        // Top-level windows the taskbar would show
        public static List<AppWindow> List()
        {
            var list = new List<AppWindow>();
            int self = Native.Pid;
            Native.EnumWindows((h, l) =>
            {
                if (!Native.IsWindowVisible(h)) return true;
                int ex = Native.GetWindowLong(h, Native.GWL_EXSTYLE);
                // owned windows (dialogs) are left out, as by Windows' taskbar, unless they ask for a button (WS_EX_APPWINDOW)
                if (Native.GetWindow(h, 4) != IntPtr.Zero && (ex & Native.WS_EX_APPWINDOW) == 0) return true; // GW_OWNER
                if ((ex & Native.WS_EX_TOOLWINDOW) != 0 && (ex & Native.WS_EX_APPWINDOW) == 0) return true;
                if (Native.Cloaked(h) || Native.GetWindowTextLength(h) == 0) return true;
                string cls = Native.ClassOf(h);
                if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Windows.UI.Core.CoreWindow") return true;
                int pid;
                Native.GetWindowThreadProcessId(h, out pid);
                if (pid == self) return true;
                string exe = Native.ProcessPath(pid);
                // Store apps run inside ApplicationFrameHost; the real app is its CoreWindow child
                if (exe != null && exe.EndsWith("\\ApplicationFrameHost.exe", StringComparison.OrdinalIgnoreCase))
                {
                    int inner = 0;
                    Native.EnumChildWindows(h, (c, l2) =>
                    {
                        int p2; Native.GetWindowThreadProcessId(c, out p2);
                        if (p2 != pid) { inner = p2; return false; }
                        return true;
                    }, IntPtr.Zero);
                    // Minimized, a Store app is suspended and its CoreWindow leaves the frame: kept by the frame's own app ID
                    // (it dropped out of the dock while minimized)
                    if (inner == 0) { if (Native.WindowAumid(h) == null) return true; exe = null; }
                    else { pid = inner; exe = Native.ProcessPath(pid); }
                }
                list.Add(new AppWindow { Handle = h, Exe = exe, Aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid), Title = Native.Title(h), Minimized = Native.IsIconic(h), Pid = exe != null ? pid : 0 });
                return true;
            }, IntPtr.Zero);
            return list;
        }

        [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h);

        // Like Windows' taskbar: never waits on the app (restoring a hung app froze Glass), brings up the app's open
        // dialog (a Save box stayed behind its window), and taps Alt only when Windows refuses the front
        // relaunch: only the Dock's own tray-hidden entries (AppWindow.Hidden) pass true
        public static void Activate(IntPtr h, bool relaunch = false)
        {
            if (!Native.IsWindowVisible(h))
            {
                // An app that hid itself to the tray (Slack, Discord, Spotify): shown from outside (SW_SHOW) it stayed frozen
                // with dead buttons. Started again, its single-instance check brings the window back the app's own way
                // An app with a tray icon is shown its own way first: a double-click on its icon (started again, OBS said
                // "already running" or opened a second copy); started again only without an icon
                string again = relaunch ? RelaunchTarget(h) : null;
                if (relaunch)
                {
                    int pid; Native.GetWindowThreadProcessId(h, out pid); // (read now: the app may destroy h before the check)
                    if (pid != 0 && pendingRelaunch.Contains(pid)) return; // (a double-click on the Dock icon: the first is still on its way)
                    TrayIcon icon = pid == 0 ? null : TrayIconOf(pid);
                    if (icon != null && TrayShow(icon, pid, again)) return;
                }
                if (again != null) { startApp(again); return; }
                if (!Native.IsIconic(h)) ShowWindowAsync(h, 5); // (nothing safe to start: shown as before)
            }
            if (Native.IsIconic(h)) ShowWindowAsync(h, Native.SW_RESTORE);
            IntPtr popup = GetLastActivePopup(h);
            IntPtr target = popup != IntPtr.Zero && Native.IsWindowVisible(popup) ? popup : h;
            if (Native.SetForegroundWindow(target)) return;
            Native.TakeForeground(target);
        }

        // Hosts run the real app from their arguments (a bare python/AutoHotkey/explorer would start the wrong thing), and a
        // copy started as the normal user can't reach an admin one: those keep SW_SHOW
        internal static readonly string[] Hosts = { "explorer", "rundll32", "dllhost", "applicationframehost", "python", "pythonw", "java", "javaw",
            "powershell", "pwsh", "cmd", "wscript", "cscript", "mshta", "conhost", "autohotkey", "autohotkey32", "autohotkey64", "autohotkeyu64" };
        internal static string RelaunchTarget(IntPtr h)
        {
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid);
            if (aumid != null && Catalog.ById(aumid) != null) return "shell:AppsFolder\\" + aumid; // (an ID with no Start entry opened an Explorer error)
            string exe = Native.ProcessPath(pid);
            if (exe == null || exe.IndexOf("\\WindowsApps\\", StringComparison.OrdinalIgnoreCase) >= 0) return null;
            if (Array.IndexOf(Hosts, System.IO.Path.GetFileNameWithoutExtension(exe).ToLowerInvariant()) >= 0) return null;
            return TrayService.NotElevated(pid) ? exe : null;
        }

        // The tray icon of h's app (its process, or another process of the same exe), double-clicked; false: no icon took it
        // Self-check (--desktop check): showing a tray-hidden app sends its icon a whole double-click (click, NIN_SELECT,
        // double-click), as Explorer does; a stand-in window takes the place of the app's icon
        internal static string TrayShowCheck()
        {
            var got = new List<int>();
            var src = new System.Windows.Interop.HwndSource(new System.Windows.Interop.HwndSourceParameters("tray check") { Width = 1, Height = 1, WindowStyle = 0 });
            try
            {
                src.AddHook((IntPtr hw, int msg, IntPtr w, IntPtr l, ref bool handled) => { if (msg == 0x8001) got.Add(l.ToInt32() & 0xFFFF); return IntPtr.Zero; });
                var icon = new TrayIcon { Hwnd = src.Handle, Callback = 0x8001, Id = 1, Version = 4, Pid = System.Diagnostics.Process.GetCurrentProcess().Id };
                TrayService.Icons.Add(icon);
                var showing = appShowing; var start = startApp; var started = new List<string>();
                appShowing = p => false; startApp = started.Add; // (the stand-in never shows: the whole sequence, and no real start)
                try
                {
                    Activate(src.Handle, true); Activate(src.Handle, true); // (a double-click on the Dock icon)
                    var f = new System.Windows.Threading.DispatcherFrame(); After(1700, () => f.Continue = false); System.Windows.Threading.Dispatcher.PushFrame(f);
                }
                finally { TrayService.Icons.Remove(icon); appShowing = showing; startApp = start; }
                string seq = string.Join(",", got.Select(m => "0x" + m.ToString("X")));
                bool ok = seq == "0x201,0x202,0x400,0x203,0x202" && pendingRelaunch.Count == 0;
                return (ok ? "PASS" : "FAIL") + " dock shows a tray-hidden app: two Dock clicks, its icon gets one click + double-click (" + seq + "), then let go";
            }
            finally { src.Dispose(); }
        }

        // Apps being shown from their tray icon right now (a second Dock click waits for the first: two copies of OBS)
        static readonly HashSet<int> pendingRelaunch = new HashSet<int>();
        // (the self-check swaps these for stand-ins)
        internal static Func<int, bool> appShowing = PidShowing;
        internal static Action<string> startApp = Catalog.Open;

        // Any visible top-level window of the process (not a tool window or an owned popup)
        static bool PidShowing(int pid)
        {
            bool found = false;
            Native.EnumWindows((w, l) =>
            {
                int p; Native.GetWindowThreadProcessId(w, out p);
                if (p == pid && Native.IsWindowVisible(w) && Native.GetWindow(w, 4) == IntPtr.Zero && (Native.GetWindowLong(w, Native.GWL_EXSTYLE) & 0x80) == 0) { found = true; return false; }
                return true;
            }, IntPtr.Zero);
            return found;
        }

        // The app's newest live tray icon (its process, or another process of the same exe)
        static TrayIcon TrayIconOf(int pid)
        {
            string exe = Native.ProcessPath(pid);
            return TrayService.Icons.LastOrDefault(i => i.Pid == pid && Native.IsWindow(i.Hwnd)) ??
                (exe == null ? null : TrayService.Icons.LastOrDefault(i => string.Equals(i.Exe, exe, StringComparison.OrdinalIgnoreCase) && Native.IsWindow(i.Hwnd)));
        }

        // Explorer's whole double-click, in two steps: the click first (Discord and other Electron apps open on it and ignore the
        // double-click alone), the double-click only if no window came (Telegram toggles on each click: it opened, then hid
        // again). Still nothing after 1.5 s: started again, its single-instance check shows the window the app's own way
        static bool TrayShow(TrayIcon icon, int pid, string again)
        {
            POINT at; Native.GetCursorPos(out at);
            if (!TrayService.Click(icon, false, at)) return false;
            pendingRelaunch.Add(pid);
            After(300, () =>
            {
                if (!appShowing(pid)) TrayService.Click(icon, false, at, true);
                After(1200, () => { pendingRelaunch.Remove(pid); if (again != null && !appShowing(pid)) startApp(again); });
            });
            return true;
        }

        static void After(int ms, Action a)
        {
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); a(); };
            t.Start();
        }

        public static void Close(IntPtr h) { Native.PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); } // WM_CLOSE
        public static void Minimize(IntPtr h) { ShowWindowAsync(h, 6); } // SW_MINIMIZE, never waiting on the app

        // Like macOS: a window dragged up under the menu bar is put back just below it (its title bar was out of reach).
        // On the end of a move or resize only (Windows' own move loop), so games and apps that place themselves are left alone.
        // Windows says "start"/"end" for both; a size change between them was a resize: there the top stops at the bar and
        // the bottom stays where it was let go (moving the whole window down pushed its bottom past where you left it).
        static IntPtr sizing;
        static int sizingW, sizingH;
        public static void MoveSizeStart(IntPtr h)
        {
            RECT r;
            sizing = Native.GetWindowRect(h, out r) ? h : IntPtr.Zero;
            sizingW = r.Width; sizingH = r.Height;
        }

        public static void OutFromUnderBar(IntPtr h)
        {
            IntPtr started = sizing; sizing = IntPtr.Zero;
            if (MenuBar.Current == null || !Native.IsWindowVisible(h) || Native.IsIconic(h) || Native.IsZoomed(h)) return;
            RECT work = Native.WorkArea(Native.MonitorFromWindow(h, 2)), frame, wr;
            if (Native.DwmGetWindowAttribute(h, 9, out frame, Marshal.SizeOf(typeof(RECT))) != 0 || !Native.GetWindowRect(h, out wr)) return;
            if (frame.Top >= work.Top || frame.Bottom <= work.Top) return; // (below the bar already; or a work area with no bar on top)
            int dy = work.Top - frame.Top;
            bool resized = started == h && (wr.Width != sizingW || wr.Height != sizingH);
            if (resized) Native.SetWindowPos(h, IntPtr.Zero, wr.Left, wr.Top + dy, wr.Width, wr.Height - dy, 0x4 | Native.SWP_NOACTIVATE | 0x4000); // NOZORDER, ASYNCWINDOWPOS
            else Native.SetWindowPos(h, IntPtr.Zero, wr.Left, wr.Top + dy, 0, 0, Native.SWP_NOSIZE | 0x4 | Native.SWP_NOACTIVATE | 0x4000);
        }

        // --shot check: a real window left under the bar comes back below it, for a move (same size) and for a resize
        // (stretched up: the bottom edge stays). Uses the same frame/work-area coordinates as the real thing.
        public static string UnderBarCheck()
        {
            if (MenuBar.Current == null) return "SKIP under the bar: no menu bar";
            var p = new System.Windows.Interop.HwndSourceParameters("GlassUnderBarCheck")
            {
                WindowStyle = 0x00CF0000 | 0x10000000,        // WS_OVERLAPPEDWINDOW, visible
                ExtendedWindowStyle = 0x80 | 0x8000000,      // tool window (not in the dock), no-activate
                PositionX = 200, PositionY = 0, Width = 300, Height = 200
            };
            using (var src = new System.Windows.Interop.HwndSource(p))
            {
                IntPtr h = src.Handle;
                RECT work = Native.WorkArea(Native.MonitorFromWindow(h, 2)), frame, wr;
                if (work.Top <= 0) return "SKIP under the bar: the bar holds no room at the top";
                int flags = 0x4 | Native.SWP_NOACTIVATE;
                // a move: the same size, top left 20 px under the bar
                Native.SetWindowPos(h, IntPtr.Zero, 200, work.Top - 20, 300, 200, flags);
                MoveSizeStart(h);
                OutFromUnderBar(h);
                Native.DwmGetWindowAttribute(h, 9, out frame, Marshal.SizeOf(typeof(RECT))); Native.GetWindowRect(h, out wr);
                bool moved = frame.Top == work.Top && wr.Height == 200;
                // a resize: 300x200 at the start, then its top stretched 40 px up under the bar
                Native.SetWindowPos(h, IntPtr.Zero, 200, work.Top + 20, 300, 200, flags);
                MoveSizeStart(h);
                Native.SetWindowPos(h, IntPtr.Zero, 200, work.Top - 20, 300, 240, flags);
                OutFromUnderBar(h);
                Native.DwmGetWindowAttribute(h, 9, out frame, Marshal.SizeOf(typeof(RECT))); Native.GetWindowRect(h, out wr);
                bool resized = frame.Top == work.Top && wr.Bottom == work.Top + 220;
                return (moved && resized ? "PASS" : "FAIL") + " windows come out from under the menu bar (move " + moved + ", resize keeps the bottom " + resized + ")";
            }
        }

        // Like Task Manager's "End task" on an app: the processes owning its windows and their child processes, forced
        // (taskkill /T: the tree, so Chrome's or Discord's helpers go too). Off the UI thread; Glass runs as admin.
        public static void EndTask(IEnumerable<int> owners)
        {
            var pids = owners.Where(id => id > 0 && id != Native.Pid).Distinct().ToList();
            if (pids.Count == 0) return;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    var psi = new System.Diagnostics.ProcessStartInfo("taskkill.exe", "/F /T " + string.Join(" ", pids.Select(id => "/PID " + id)))
                        { UseShellExecute = false, CreateNoWindow = true };
                    using (var k = System.Diagnostics.Process.Start(psi)) k.WaitForExit(10000);
                }
                catch (Exception e) { Log.Write(e); }
            });
        }
    }

    // ---------------------------------------------------------------- window events (out of context, no injection)

    public static class Events
    {
        public static event Action<int, IntPtr> Raised;
        static readonly List<WinEventProc> keep = new List<WinEventProc>();
        static readonly List<IntPtr> hooks = new List<IntPtr>();

        public static void Start()
        {
            Hook(Native.EVENT_SYSTEM_FOREGROUND, Native.EVENT_SYSTEM_FOREGROUND);
            Hook(Native.EVENT_SYSTEM_MINIMIZESTART, Native.EVENT_SYSTEM_MINIMIZEEND);
            Hook(Native.EVENT_OBJECT_DESTROY, Native.EVENT_OBJECT_HIDE);
            Hook(Native.EVENT_OBJECT_CLOAKED, Native.EVENT_OBJECT_UNCLOAKED);
            Hook(0x0A, 0x0B); // EVENT_SYSTEM_MOVESIZESTART/END: once per drag, not per mouse move
            Raised += (ev, h) => { if (ev == 0x0A) Windows.MoveSizeStart(h); else if (ev == 0x0B) Windows.OutFromUnderBar(h); };
            // Window moves (maximize/resize: the dock hides at once) from the app in front only, and none while a game is:
            // hooked for every app, Windows woke Glass for every window and mouse move, the game's included
            Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) FollowFront(); };
            FollowFront();
        }

        static IntPtr moveHook;
        static int movePid = -1;
        static WinEventProc moveProc;

        // (also every second from the menu bar: a game can go fullscreen without the front window changing)
        public static void FollowFront()
        {
            int pid; Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
            if (pid != 0 && Glass.Focus.Gaming()) pid = 0; // 0: no hook
            if (pid == movePid) return;
            movePid = pid;
            if (moveHook != IntPtr.Zero) { Native.UnhookWinEvent(moveHook); moveHook = IntPtr.Zero; }
            if (pid == 0) return;
            if (moveProc == null) moveProc = (hook, ev, h, obj, child, thread, time) => { if (obj == 0 && child == 0 && h != IntPtr.Zero && Raised != null) Raised(ev, h); };
            moveHook = Native.SetWinEventHook(Native.EVENT_OBJECT_LOCATIONCHANGE, Native.EVENT_OBJECT_LOCATIONCHANGE, IntPtr.Zero, moveProc, pid, 0, Native.WINEVENT_OUTOFCONTEXT | Native.WINEVENT_SKIPOWNPROCESS);
        }

        static void Hook(int min, int max)
        {
            WinEventProc p = (hook, ev, h, obj, child, thread, time) =>
            {
                if (obj != 0 || child != 0 || h == IntPtr.Zero) return;
                if (Raised != null) Raised(ev, h);
            };
            keep.Add(p);
            hooks.Add(Native.SetWinEventHook(min, max, IntPtr.Zero, p, 0, 0, Native.WINEVENT_OUTOFCONTEXT | Native.WINEVENT_SKIPOWNPROCESS));
        }

        public static void Stop()
        {
            foreach (IntPtr h in hooks) Native.UnhookWinEvent(h);
            hooks.Clear();
            if (moveHook != IntPtr.Zero) { Native.UnhookWinEvent(moveHook); moveHook = IntPtr.Zero; movePid = -1; }
        }
    }

    // ---------------------------------------------------------------- hotkeys

    public static class Hotkeys
    {
        static HwndSource sink;
        static readonly Dictionary<int, Action> actions = new Dictionary<int, Action>();
        static readonly Dictionary<int, int[]> keys = new Dictionary<int, int[]>();
        static bool paused;

        // While a game is in front Glass lets go of its shortcuts, so Ctrl+Up / Alt+F1 / Alt+Space reach the game
        // (and NVIDIA's Alt+F1). Taken back when the game leaves the front.
        static readonly HashSet<int> lost = new HashSet<int>(); // taken back but another app had it: tried again on each check

        public static void Pause(bool pause)
        {
            if (sink == null) return;
            if (pause != paused)
            {
                paused = pause;
                lost.Clear();
                foreach (int id in keys.Keys)
                    if (pause) Native.UnregisterHotKey(sink.Handle, id);
                    else Take(id);
            }
            else if (!pause) foreach (int id in lost.ToList()) Take(id);
        }

        static void Take(int id)
        {
            int[] k = keys[id];
            if (Native.RegisterHotKey(sink.Handle, id, k[0] | 0x4000, k[1])) lost.Remove(id);
            else if (lost.Add(id)) Log.Write("shortcut " + id + " is taken by another app; trying again every 2 s");
        }

        public static bool Add(int id, int mods, int vk, Action a)
        {
            if (sink == null)
            {
                sink = new HwndSource(new HwndSourceParameters("GlassHotkeys") { ParentWindow = new IntPtr(-3) }); // message-only
                sink.AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
                {
                    Action act;
                    if (msg == 0x312 && actions.TryGetValue(w.ToInt32(), out act)) { act(); handled = true; }
                    return IntPtr.Zero;
                });
            }
            actions[id] = a;
            keys[id] = new[] { mods, vk };
            if (paused) return true;
            Take(id); // (taken by another app at start: tried again with the others, every 2 s)
            return !lost.Contains(id);
        }

        public static void Clear() { if (sink != null) foreach (int id in actions.Keys) Native.UnregisterHotKey(sink.Handle, id); }

        // Taken (on) or let go (off)
        public static void Set(int id, bool on, int mods, int vk, Action a)
        {
            if (on) { if (!keys.ContainsKey(id)) Add(id, mods, vk, a); return; } // (held already: registering again fails and looked "taken")
            if (sink != null && keys.ContainsKey(id)) Native.UnregisterHotKey(sink.Handle, id);
            actions.Remove(id); keys.Remove(id); lost.Remove(id);
        }
    }

    // ---------------------------------------------------------------- app

    public static class App
    {
        public static Application Wpf;
        public static Dock Dock;
        public static int AnimFps = 120; // the animation frame rate this run started with (Settings > Animations: a change waits for a restart)
        public static Widgets Widgets;
        public static double SystemDpi = 1;
        public static bool ShotMode;
        static Spotlight spotlight;
        static Launchpad launchpad;
        static System.Windows.Forms.NotifyIcon tray;
        static Mutex single;

        public static Spotlight Spotlight { get { if (spotlight == null) spotlight = new Spotlight(); return spotlight; } }
        public static Launchpad Launchpad { get { if (launchpad == null) launchpad = new Launchpad(); return launchpad; } }
        public static void LaunchpadClosed(Launchpad l) { if (launchpad == l) launchpad = null; } // (the Apps grid is hidden between openings and closed after 2 minutes unused (or for a game): the next open after that makes a new one)

        [STAThread]
        public static void Main(string[] args)
        {
            if (args.Length >= 2 && args[0] == "--drag") { DragOut.Run(args[1]); return; } // the drag helper (DragOut.cs), running as you
            if (args.Length >= 2 && args[0] == "--trash") { DragOut.Recycle(args[1]); return; } // the Trash helper, running as you
            if (args.Length >= 2 && args[0] == "--activate") { JumpLists.Activate(args[1]); return; } // a Store app's jump list item with arguments, activated as you (JumpLists.cs)
            if (args.Length >= 3 && args[0] == "--toast") { Toasts.Run(args[1], args[2], args.Length > 3 ? args[3] : null, args.Length > 4 ? args[4] : null); return; } // a notification's click or button, run as you (Toasts.cs)
            if (args.Length >= 2 && args[0] == "--do") { DesktopMenu.Send(args[1]); return; } // desktop right-click (Nilesoft): hand the verb to the running Glass
            if (args.Length >= 2 && args[0] == "--desktop") { DesktopMenu.Shell(args[1]); return; } // Glass's desktop menu: the not-admin copy that talks to Explorer's desktop
            bool fresh;
            single = new Mutex(true, args.Length >= 2 && (args[0] == "--shot" || args[0] == "--perf") ? "Local\\GlassShot" : "Local\\GlassDesktop", out fresh); // shots can run next to the live copy
            if (!fresh)
            {
                // A silent update (Updater) started this copy: wait for the old one to finish closing
                if (args.Length == 0 || (args[0] != "--wait" && args[0] != "--restart")) return; // (--restart: a setting that needs a fresh start)
                try { if (!single.WaitOne(8000)) { Log.Write("started with --wait, but the running copy didn't close within 8 s"); return; } } catch (AbandonedMutexException) { }
            }
            Watchdog.AfterHang = args.Length >= 2 && args[0] == "--restart" && args[1] == "--hung";
            Wpf = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            Wpf.DispatcherUnhandledException += (s, e) => { Log.Write(e.Exception); e.Handled = true; };
            bool fromUpdate = args.Length > 0 && args[0] == "--wait";
            DateTime began = DateTime.UtcNow;
            AppDomain.CurrentDomain.UnhandledException += (s, e) =>
            {
                Log.Write(e.ExceptionObject); Taskbar.Restore(); Notify.Stop(); Hud.Unblank();
                if (fromUpdate && (DateTime.UtcNow - began).TotalSeconds < 60) Updater.RollBack();
            };
            // Every animation's frame rate: 120 matches the screen, 60 costs about half the animation CPU (Settings > Animations; WPF takes it once, so a change waits for a restart)
            AnimFps = Settings.Get("anim_fps", "120") == "60" ? 60 : 120;
            Timeline.DesiredFrameRateProperty.OverrideMetadata(typeof(Timeline), new FrameworkPropertyMetadata(AnimFps));
            using (var g = System.Drawing.Graphics.FromHwnd(IntPtr.Zero)) SystemDpi = g.DpiX / 96.0;
            GlassWindow.Highlights = Settings.On("highlights", true);

            if (args.Length >= 2 && args[0] == "--shot") { ShotMode = true; Shots.Run(args[1], args.Length >= 3 && args[2] == "click-only"); return; }
            if (args.Length >= 2 && args[0] == "--perf") { ShotMode = true; Perf.Run(args[1], args.Length >= 3 && args[2] == "alive"); return; } // real-window frame timings (Perf.cs)

            Settings.Set("quit", "0"); // ModePicker restarts Glass if it dies without quit=1 (a crash)
            Catalog.LoadAsync(Wpf.Dispatcher);
            Events.Start();
            if (Settings.On("menubar", true)) TrayService.Start();
            Action shell = () =>
            {
                LiquidProgram.Prepare(); // after fullscreen hold, in parallel with creating the bar
                // (each only if the tray menu's switches haven't made it meanwhile: App.Apply, during a held start)
                if (Settings.On("menubar", true) && MenuBar.Current == null) { MenuBar.Current = new MenuBar(); MenuBar.Current.Show(); }
                if (Settings.On("dock", true) && Dock == null) { Dock = new Dock(); Dock.Start(); }
                if (MenuBar.Current != null || Dock != null) Dropdown.ScheduleFirstSpare();
                // The dock and menu bar replace the taskbar (its tray icons are in the menu bar)
                TaskbarRule();
                if (Settings.On("widgets", true) && Widgets == null) { Widgets = new Widgets(); Widgets.Start(); }
            };
            // Started under a fullscreen game (a graphics-memory or freeze restart): the bar, dock and widgets wait till it's
            // gone, so no window shows over it or takes the focus. After a game or freeze restart (--restart --game / --hung) they
            // wait for 2 clear checks in a row: a fresh Glass hasn't seen the game yet, so an overlay (Discord, Steam) in front of
            // it read as "not fullscreen". A Settings restart shows them at once (holding flashed the taskbar for 2 s)
            bool held = args.Length >= 2 && args[0] == "--restart" && (args[1] == "--hung" || args[1] == "--game");
            if (held || Glass.Focus.Fullscreen())
            {
                if (Glass.Focus.Fullscreen()) Log.Write("started under a fullscreen app: the bar and dock wait for it to close");
                int clear = 0;
                var wait = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
                wait.Tick += (s, e) => { if (Glass.Focus.Fullscreen()) { clear = 0; return; } if (++clear < 2) return; wait.Stop(); shell(); };
                wait.Start();
            }
            else shell();
            if (Settings.On("menubar", true)) Notify.Start(); // macOS-style banners and Notification Center
            else Notify.Stop(); // (no Glass banners: Windows' own back on, even ones a killed Glass left off)
            if (Settings.On("minimize_fx", true)) MinimizeFx.Start();
            else MinimizeFx.SetWindowFx(true); // WindowFX's own minimize/restore back, if a killed Glass left them off
            // (not over a game: a full-screen Glass window taking the foreground can knock it out of fullscreen)
            Shortcuts();
            Events.Raised += (ev, h) => { if (ev != Native.EVENT_SYSTEM_FOREGROUND) return; bool game = Glass.Focus.GameHold() != null; Hotkeys.Pause(game); GpuMemory.Tick(game); };
            var keysBack = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) }; // (a game can go fullscreen without the front window changing)
            keysBack.Tick += (s, e) => { bool game = Glass.Focus.GameHold() != null; Hotkeys.Pause(game); GpuMemory.Tick(game); }; // (GpuMemory: a game marks the graphics memory to go)
            keysBack.Start();
            // Games in Spotlight, and Focus knows game folders from the start (also after a freeze-guard restart mid-game)
            new Thread(() => GameLib.Scan()) { IsBackground = true, Priority = ThreadPriority.BelowNormal }.Start();
            Appearance.Start(); // dark / light / auto (Glass and Windows' theme)
            Wpf.Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, new Action(Friday.Apply)); // (her wake word listens from the start, not from the first click)
            Media.Start(); // what's playing, for the Now Bar, widget and Control Center
            Lyrics.Start();
            Privacy.Start(); // orange / green dots while the mic / camera is in use
            ShowDesktop.Start(); // top-right hot corner and click-on-empty-wallpaper
            DesktopMenu.Start(); // "Glass.exe --do <verb>" from the desktop right-click menu
            Screenshot.Start(); // floating thumbnail after a screenshot (Lightshot, Win+Shift+S, PrtSc)
            ScreenTime.Start(); // counted from the start, so the widget has today's numbers whenever it's added
            // Nothing on screen waits for these: started one at a time once the menu bar, dock and widgets are up
            // (Glass usually starts with Windows, when every other app is starting too)
            Later(
                BuildTray,
                () => Glass.Launchpad.Prewarm(), // the Apps grid's window and tiles made ahead (its first opening was blocked ~600 ms); again after each close
                () => Spotlight.Prewarm(), // Spotlight's window made now, not at the first Alt+Space (~330 ms off the first opening; +50 MB private commit, working set unchanged)
                Hud.Start, // Glass's volume/brightness HUD (Windows' own popup hidden); its WMI watcher is slow to connect
                Calendar.Start, // your next meeting in the Now Bar (when a Google Calendar link is set)
                ReminderClock.Start, // reminders fire even with the widget off
                Bluetooth.Watch, // a device connecting shows in the Now Bar
                Updater.Start);

            // Keep memory low between uses: Windows takes back unused pages after things settle
            var trim = new DispatcherTimer { Interval = TimeSpan.FromMinutes(2) };
            int skipped = 0;
            trim.Tick += (s, e) =>
            {
                if (Busy || Glass.Focus.Gaming()) return; // (a full collection mid-game can hitch it)
                GpuMemory.Unseen(); // (the Apps grid's / Mission Control's graphics memory, freed while nobody's looking)
                if (Native.IdleSeconds() < 60 && ++skipped < 4) return; // (nor while you type or scroll: up to 8 min later)
                skipped = 0;
                // Icon reads leave big temporary buffers (256 KB each); compact them away before trimming
                System.Runtime.GCSettings.LargeObjectHeapCompactionMode = System.Runtime.GCLargeObjectHeapCompactionMode.CompactOnce;
                GC.Collect();
                Native.TrimMemory();
            };
            trim.Start();
            Watchdog.Start(Wpf.Dispatcher);
            Wpf.Run();
        }

        // Runs each step 0.5 s apart from 2 s after start, when the UI thread has nothing else to do
        static void Later(params Action[] steps)
        {
            int next = 0;
            var t = new DispatcherTimer(DispatcherPriority.ApplicationIdle) { Interval = TimeSpan.FromSeconds(2) };
            t.Tick += (s, e) =>
            {
                t.Interval = TimeSpan.FromMilliseconds(500);
                if (next >= steps.Length) { t.Stop(); return; }
                try { steps[next++](); } catch (Exception ex) { Log.Write(ex); }
            };
            t.Start();
        }

        public static bool Busy { get { return (spotlight != null && spotlight.IsVisible) || (launchpad != null && launchpad.IsVisible); } }

        static void BuildTray()
        {
            tray = new System.Windows.Forms.NotifyIcon { Text = "Glass", Visible = true, Icon = TrayIcon() };
            var menu = new System.Windows.Forms.ContextMenuStrip();
            menu.Items.Add("Spotlight  (Alt+Space)", null, (s, e) => Spotlight.Toggle());
            menu.Items.Add("Apps  (Alt+F1)", null, (s, e) => Launchpad.Toggle());
            menu.Items.Add("Control Center", null, (s, e) => ControlCenter.Toggle());
            menu.Items.Add(new System.Windows.Forms.ToolStripSeparator());
            AddToggle(menu, "Menu bar", "menubar", true);
            AddToggle(menu, "Hide Windows taskbar", "hide_taskbar", true);
            AddToggle(menu, "Dock", "dock", true);
            AddToggle(menu, "Desktop widgets", "widgets", true);
            AddToggle(menu, "Dock magnification", "magnify", true);
            AddToggle(menu, "Minimize into dock", "minimize_fx", true);
            AddToggle(menu, "Glass highlights", "highlights", true);
            menu.Items.Add("Weather city…", null, (s, e) => Weather.AskCity());
            menu.Items.Add(new System.Windows.Forms.ToolStripSeparator());
            menu.Items.Add("Quit Glass", null, (s, e) => Quit());
            tray.ContextMenuStrip = menu;
            tray.MouseClick += (s, e) => { if (e.Button == System.Windows.Forms.MouseButtons.Left) Spotlight.Toggle(); };
        }

        static void AddToggle(System.Windows.Forms.ContextMenuStrip menu, string label, string key, bool def)
        {
            var item = new System.Windows.Forms.ToolStripMenuItem(label) { Checked = Settings.On(key, def), CheckOnClick = true };
            item.Click += (s, e) => Apply(key, item.Checked);
            menu.Opening += (s, e) => item.Checked = Settings.On(key, def); // also switchable from the Glass menu: show what's true now
            menu.Items.Add(item);
        }

        // A Glass setting switched in the tray or Glass menu takes effect at once (Glass never restarts for it)
        public static void Apply(string key, bool on)
        {
            Settings.Set(key, on ? "1" : "0");
            if (key.StartsWith("live_") && NowBar.Current != null) NowBar.Current.Update(); // (a live activity type switched)
            if (key.StartsWith("anim")) Motion.Recheck(); // (a live animation switched on / off: starts or stops now)
            try
            {
                switch (key)
                {
                    case "magnify": Glass.Dock.Magnify = on; break;
                    case "highlights": GlassWindow.Highlights = on; break;
                    case "iphone": Theme.IPhone = on; break; // (next time each thing opens / changes)
                    case "reduce_motion": Theme.ReduceMotion = on; break;
                    case "lyrics": Lyrics.Check(); break;
                    case "dim_widgets": if (Widgets != null) Widgets.Dim(Native.GetForegroundWindow()); break;
                    case "solid_glass": GlassWindow.Solid = on; GlassWindow.SetTint(GlassWindow.Tint); break; // (re-tints every open glass window and the dock)
                    case "key_spotlight": case "key_apps": case "key_mission": case "key_friday": Shortcuts(); break;
                    case "friday_on": Shortcuts(); if (MenuBar.Current != null) MenuBar.Current.Options(); Friday.Apply(); break;
                    case "privacy_dots": Privacy.Check(); break;
                    case "clock_seconds": case "clock_date": case "battery_pct": case "bar_weather": case "app_menus": case "bar_autohide":
                    case "bar_sound": case "bar_battery": case "bar_bt": case "bar_wifi": case "bar_cc": case "bar_search": case "bar_friday":
                        if (MenuBar.Current != null) MenuBar.Current.Options();
                        break;
                    case "minimize_fx": if (on) MinimizeFx.Start(); else MinimizeFx.Stop(); break;
                    case "widgets":
                        if (on && Widgets == null) { Widgets = new Widgets(); Widgets.Start(); }
                        else if (Widgets != null) Widgets.ShowAll(on);
                        break;
                    case "dock":
                        if (on && Dock == null) { Dock = new Dock(); Dock.Start(); Dropdown.ScheduleFirstSpare(); }
                        else if (Dock != null) Dock.SetOn(on);
                        break;
                    case "menubar":
                        if (on && MenuBar.Current == null) { TrayService.Start(); MenuBar.Current = new MenuBar(); MenuBar.Current.Show(); Dropdown.ScheduleFirstSpare(); Notify.Start(); }
                        else if (MenuBar.Current != null) MenuBar.Current.SetOn(on);
                        break;
                }
            }
            catch (Exception e) { Log.Write(e); }
            TaskbarRule();
        }

        // Explorer's taskbar stays hidden only while both the dock and the menu bar are on (they replace it)
        static void TaskbarRule()
        {
            bool hide = Dock != null && !Dock.Off && MenuBar.Current != null && !MenuBar.Current.Off && Settings.On("hide_taskbar", true);
            if (hide) Taskbar.Hide(); else Taskbar.Restore();
        }

        // Glass's shortcuts, each switchable in Settings > General (off: the key goes to the app, as without Glass)
        public static void Shortcuts()
        {
            Hotkeys.Set(1, Settings.On("key_spotlight", true), 0x1, 0x20, () => { if (Glass.Focus.GameHold() == null) Spotlight.Toggle(); }); // Alt+Space
            Hotkeys.Set(2, Settings.On("key_apps", true), 0x1, 0x70, () => { if (Glass.Focus.GameHold() == null) Launchpad.Toggle(); }); // Alt+F1 (also NVIDIA's screenshot key)
            Hotkeys.Set(3, Settings.On("key_mission", true), 0x2, 0x26, () => { if (Glass.Focus.GameHold() == null) MissionControl.Toggle(); }); // Ctrl+Up (macOS's key)
            Hotkeys.Set(5, Settings.On("key_forcequit", true), 0x3, 0x1B, ForceQuit.Open); // Ctrl+Alt+Esc: Force Quit (macOS's Cmd+Opt+Esc)
            Hotkeys.Set(4, Settings.On("key_friday", true) && Friday.On, 0, 0x7C, () => { if (Glass.Focus.GameHold() == null) Friday.Summon(); }); // F13: what G-Helper's M4 key sends (set there: M4 > Custom > 7C)
        }

        public static void Quit() { Quit(false); }

        // A fresh copy takes over (it waits for this one to close): for settings that only apply at start
        // quiet: over a game (GpuMemory). The taskbar stays hidden and the bar's screen strip reserved, so nothing changes
        // on screen; the new Glass shows the bar and dock only once the fullscreen game is gone (see the start-up)
        public static void Restart() { Restart(false); } // (Settings' Restart button takes it as an Action)
        public static void Restart(bool quiet)
        {
            try { Process.Start(Process.GetCurrentProcess().MainModule.FileName, quiet ? "--restart --game" : "--restart"); } // (--game: the new copy holds the bar and dock back)
            catch (Exception e) { Log.Write(e); return; }
            Quit(true, quiet);
        }

        public static void Quit(bool forUpdate, bool quiet = false)
        {
            Watchdog.Stop(); // (closing down isn't a freeze)
            try
            {
                // quit on purpose: ModePicker leaves it closed (retried: a busy file left quit=0, and ModePicker started it again)
                if (!forUpdate) for (int i = 0; i < 3 && !Settings.TrySetPersisted("quit", "1"); i++) System.Threading.Thread.Sleep(150);
                ScreenTime.Flush();
                if (Dock != null) Dock.SaveHidden(); // (the new copy's Dock keeps the apps hidden to the tray)
                if (!quiet) MinimizeFx.Stop(); // (quiet: its Windows setting broadcast reached the game, and the new copy's Start sends another)
                if (!quiet) Taskbar.Restore();
                Notify.Stop(); // Windows shows its own banners again
                Hud.Unblank(); // and its own volume / G-Helper popups
                if (MenuBar.Current != null && !quiet) MenuBar.Current.Unreserve(); // (quiet: a work-area change would reach the game)
                TrayService.Stop();
                Events.Stop();
                Hotkeys.Clear();
                if (tray != null) { tray.Visible = false; tray.Dispose(); }
                single.ReleaseMutex();
            }
            catch { }
            Wpf.Shutdown();
        }

        static System.Drawing.Icon TrayIcon()
        {
            using (var b = new System.Drawing.Bitmap(32, 32))
            using (var g = System.Drawing.Graphics.FromImage(b))
            {
                g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
                using (var path = new System.Drawing.Drawing2D.GraphicsPath())
                {
                    path.AddArc(3, 7, 10, 10, 180, 90); path.AddArc(19, 7, 10, 10, 270, 90);
                    path.AddArc(19, 15, 10, 10, 0, 90); path.AddArc(3, 15, 10, 10, 90, 90); path.CloseFigure();
                    using (var br = new System.Drawing.SolidBrush(System.Drawing.Color.FromArgb(200, 255, 255, 255))) g.FillPath(br, path);
                }
                return System.Drawing.Icon.FromHandle(b.GetHicon());
            }
        }
    }
}
