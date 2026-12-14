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
        internal static Dropdown Current { get { return current; } } // (CcPerf)
        internal static void RebuildOpen(string menu)
        {
            if (current != null && current.key == menu && !current.closing && !current.asleep) current.Rebuild();
        }
        static string lastKey;
        static long dismissedAt;
        // (8 top, 10 bottom: with a header's or a last row's own spacing, the text and icons sit 14 px from the glass's top and
        // bottom edge, the owner's rule (MenuCheck); the sides keep 6, the row highlight's inset, and rows pad their text to 14)
        public readonly StackPanel Body = new StackPanel { Margin = new Thickness(6, 8, 6, 10) };
        double width; // (a spare window takes the next menu's)
        Action<Dropdown> fill; // (a warm panel takes the opener's)
        bool asleep; // a warm panel, hidden: nothing rebuilds it until it opens again
        bool closing;

        public static readonly FontFamily Icons = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");

        // The menus' glass ("Mac frost", picked by the user from three): blur (capture shrink factor), tint (<0 darker), rim light
        public static readonly double[] Look = { 28, -0.18, 0.25 };
        static readonly Brush On = Theme.OnFill, Ink = Theme.OnInk;

        // Opens the panel for key under anchor (null = top right), or closes it if it's the one open
        // from: a shape on screen (DIPs) the panel grows out of and shrinks back into (ControlCenter.OpenFrom: the menu bar's
        // right island); Rect.Empty: the usual spring
        public static void Toggle(string key, FrameworkElement anchor, double width, Action<Dropdown> fill, Rect from)
        {
            pendingFrom = from;
            try { Toggle(key, anchor, width, fill); }
            finally { pendingFrom = Rect.Empty; }
        }
        static Rect pendingFrom = Rect.Empty;
        Rect from = Rect.Empty; // (this opening's shape)

        void Enter()
        {
            if (key == "cc") ControlCenter.StartOpening();
            if (!from.IsEmpty && Motion.On(MotionArea)) MorphFrom(from, Motion.Ms(MotionArea, 320));
            else SpringIn(0.95);
        }

        public static void Toggle(string key, FrameworkElement anchor, double width, Action<Dropdown> fill)
        {
            if (current != null) { bool same = lastKey == key; current.Dismiss(); if (same) return; }
            else if (lastKey == key && dismissedAt != 0 &&
                (Stopwatch.GetTimestamp() - dismissedAt) * 1000.0 / Stopwatch.Frequency < 350) return; // that click is what closed it
            lastKey = key;
            dismissedAt = 0;
            Dropdown d;
            bool reuse = warm.TryGetValue(key, out d) && d.width == width && d.asleep;
            if (!reuse && (Pooled(key) || Keeps(key)) && (d = TakeSpare()) != null)
            {
                d.Reconfigure(key, width);
                // Promote an already drawn window on first use. CC keeps its own clip and height from here on.
                if (Keeps(key)) { d.Morphs(); warm[key] = d; RearmSpare(); }
                reuse = true;
            }
            var sw = Stopwatch.StartNew(); var steps = new System.Text.StringBuilder(); // (CcPerf: where an opening's time goes)
            Action<string> mark = n => { steps.Append(n).Append(" ").Append(sw.Elapsed.TotalMilliseconds.ToString("F1")).Append(" "); sw.Restart(); };
            if (!reuse) { d = Make(key, width); mark("make"); }
            // The top of CC stays put as tiles unfold. Pin one backdrop down to its maximum extent,
            // avoiding a visible capture during the spring without making the HWND screen tall.
            if (key == "cc")
            {
                d.CaptureOnce = true;
                d.CaptureHeight = SystemParameters.PrimaryScreenHeight - (MenuBar.Current != null ? MenuBar.BarHeight : 0) - 24 + 2 * Shadow;
            }
            d.opening++;
            d.fill = fill;
            d.from = pendingFrom;
            current = d;
            d.Closed += (s, e) => { if (current == d) current = null; };
            if (!reuse && key == "cc")
            {
                // No idle spare yet. Mount the actual panel at minimum height without activation,
                // then use the same capture, layout and single move-in as an adopted spare.
                d.parked = true;
                d.Left = -30000;
                d.ShowActivated = false;
                d.Height = 2 * Shadow + 1;
                d.BackdropFill = Theme.Bar;
                d.Show(); mark("mount");
                d.ShowActivated = true;
                reuse = true;
            }
            if (!reuse)
            {
                d.Place(anchor);
                d.Rebuild(); mark("rebuild");
                d.Show(); mark("show"); d.Activate(); mark("activate");
                OpenSteps = steps.ToString();
                return;
            }
            // a kept window, parked off screen and still shown: fresh content, then its glass read on a pool thread for where it
            // will be (GlassWindow.ReadGlassFor), then moved in. No Show, no glass read on the UI thread (they were 20-40 and 8-15 ms).
            d.StopIdle();
            d.asleep = false;
            Point at = d.Spot(anchor); mark("place");
            if (key != "cc") { d.Rebuild(); mark("rebuild"); }
            int asked = d.opening;
            var clock = Stopwatch.StartNew();
            d.ReadGlassFor(new Rect(at.X, at.Y, d.Width, key == "cc" ? d.CaptureHeight : d.Height), () =>
            {
                var moveIn = Stopwatch.StartNew();
                d.parked = false;
                d.Left = at.X; d.Top = at.Y;
                d.Topmost = false; d.Topmost = true; // (back on top of the other topmost windows)
                d.Enter();
                d.Activate();
                ShownAfterMs = clock.Elapsed.TotalMilliseconds;
                MoveInMs = moveIn.Elapsed.TotalMilliseconds;
            }, () => d.Still(asked) && d.IsLoaded); // reject stale glass before applying it to a reused panel
            mark("read queued");
            if (key == "cc") { d.Rebuild(); mark("rebuild"); }
            OpenSteps = steps.ToString();
        }

        static Dropdown Make(string key, double width)
        {
            var d = new Dropdown(width) { PassOutside = true, ColourMenu = key, key = key }; // (Glass colour "Each menu its own")
            d.MotionArea = key.StartsWith("friday") ? "island" : key == "nc" ? "nc_open" : "menus"; // (Control Center opens like any menu; Notification Center its own way)
            if (key == "cc" || key == "nc" || key == "widgets") d.Morphs(); // (these grow and shrink in place: see Fit; nc / widgets asked by the nc-widgets session)
            if (Keeps(key))
            {
                Dropdown old;
                if (warm.TryGetValue(key, out old) && old != d && old.asleep) old.Close();
                warm[key] = d;
            }
            return d;
        }

        // ---- Spare windows (smoothness: making and first-drawing a menu's window froze the screen 150-240 ms on every opening,
        // the menu's own content under 1 ms). A closed menu is hidden, emptied and kept (two at most: one can still be springing
        // out while the next menu opens in the other); the next menu of any kind takes one, with its own width, colour and
        // motion. The first is made a few seconds after Glass starts (not during a game). Freed like warm Control Center: when a
        // game starts, when the displays change, after 10 minutes unused. Control Center can adopt one permanently.
        // Notification Center, widgets and FRIDAY use their own windows.
        static readonly List<Dropdown> spares = new List<Dropdown>();
        internal static int Made; // (windows made, for CcPerf)
        internal static string OpenSteps; // (the last reused opening, step by step in ms, for CcPerf)
        internal static double ShownAfterMs, MoveInMs; // (the last reused opening: its glass read and move in; CcPerf)
        const int SpareCount = 2;
        static bool Pooled(string key) { return key != null && !Keeps(key) && key != "nc" && key != "widgets" && !key.StartsWith("friday"); }

        // Each opening's number: an answer that arrives later (a scan, a join) rebuilds this window only if it still shows the
        // menu that asked (a spare may show another menu by then)
        int opening;
        public int Opening { get { return opening; } }
        public bool Still(int openingNumber) { return IsVisible && !asleep && !closing && opening == openingNumber; }

        // Parked: closed, emptied, and kept shown where no screen is (moving it back in is far cheaper than showing a hidden window)
        bool parked;
        protected override bool BackdropUpdatesAllowed { get { return !parked && !asleep; } }
        void Park() { shapeRun++; Left = -30000; parked = true; Asleep(); } // (shapeRun: a glide still running stops here, not off screen)
        // On screen and open (a parked window counts as visible to WPF)
        public bool Showing { get { return IsVisible && !parked && !asleep; } }

        static Dropdown TakeSpare()
        {
            foreach (Dropdown s in spares) if (s.asleep) { spares.Remove(s); return s; }
            return null;
        }

        void Reconfigure(string key, double width)
        {
            this.key = key;
            ColourMenu = key;
            MotionArea = key.StartsWith("friday") ? "island" : "menus";
            if (this.width != width) { this.width = width; GlassWidth = width; }
            if (IsLoaded) ApplyColour(false);
        }

        static System.Windows.Threading.DispatcherTimer spareDelay;
        // The first click used to start the eight-second timer when no other code touched
        // Dropdown during startup. Start the existing single spare after the shell is drawn.
        internal static void ScheduleFirstSpare()
        {
            if (spareDelay != null) return;
            ControlCenter.Prefetch(); // let the original one-shot device read run before the timer, too
            spareDelay = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            spareDelay.Tick += (s, e) =>
            {
                spareDelay.Stop();
                App.Wpf.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.ApplicationIdle, new Action(() =>
                {
                    if (!spareDelay.IsEnabled) MakeSpare(); // a game or display change may have postponed it again
                }));
            };
            spareDelay.Start();
        }

        // FreeWarm is called every two seconds during games. A single delayed attempt follows the last call.
        static void RearmSpare()
        {
            if (spareDelay == null || App.ShotMode) return;
            spareDelay.Stop();
            spareDelay.Interval = TimeSpan.FromSeconds(8);
            spareDelay.Start();
        }

        // Made and drawn once where no screen is, without taking the focus, then hidden as a spare
        internal static void MakeSpare()
        {
            if (current != null || Glass.Focus.GameHold() != null) { RearmSpare(); return; }
            LogoMenu.Prefetch(); // (the logo menu's recent items, read off the UI thread before its first opening)
            ControlCenter.Prefetch();
            if (spares.Count > 0) return;
            var d = new Dropdown(300) { PassOutside = true, ColourMenu = "spare", key = "spare", MotionArea = "menus" };
            d.asleep = true;
            d.ShowActivated = false;
            d.Left = -30000;
            d.Fit();
            EventHandler drawn = null;
            drawn = (s, e) =>
            {
                d.ContentRendered -= drawn;
                d.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() =>
                {
                    if (!d.IsVisible || current == d) return;
                    d.ShowActivated = true; d.Park(); // (stays shown, off screen)
                    if (spares.Count < SpareCount) spares.Add(d); else d.Close();
                }));
            };
            d.ContentRendered += drawn;
            d.Show();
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
        internal ScrollViewer Scroller { get { return scroller; } } // (CcPerf)

        // Panels close as "Closed" for their builders' clean-up whether the window is destroyed or hidden: a hidden one raises it
        // too, and then forgets the handlers (they were for that opening)
        public new event EventHandler Closed;
        void Ended() { EventHandler c = Closed; Closed = null; if (c != null) c(this, EventArgs.Empty); }

        // Every hidden warm panel closed (a game started: its GPU memory goes with it; the displays changed)
        public static void FreeWarm()
        {
            foreach (Dropdown d in warm.Values.ToList()) if (d.asleep) { warm.Remove(d.key); d.Close(); }
            foreach (Dropdown d in spares.ToList()) if (d.asleep) { spares.Remove(d); d.Close(); }
            RearmSpare();
        }

        // ---- A page slid in over the menu, in the same window (round 5: the logo menu's "See all ›" Recent page): a picture
        // of what showed slides a little left and fades, the page comes in from the right with a "‹ Title" header, and the glass
        // glides between the two heights (its shape and a clip each frame, as Control Center's: no layout per frame). The
        // header, Esc, Left or Backspace slides back. PageKeys: the page's own keys (letters filter a list).
        Action<Dropdown> mainFill;
        public bool InPage { get { return mainFill != null; } }
        public Func<Key, bool> PageKeys;
        readonly RectangleGeometry slideClip = new RectangleGeometry();
        int slideRun;

        // frozen: the page updates its own controls (a join or a pairing in progress), so the menu's background refreshes (a
        // Wi-Fi scan, a Bluetooth status) don't rebuild it under the typing
        public void Push(string title, Action<Dropdown> page, bool frozen = false)
        {
            if (InPage || asleep || closing) return;
            Action<Dropdown> main = fill;
            Slide(() => { mainFill = main; pageFrozen = frozen; fill = dd => { dd.Add(PageHeader(dd, title)); page(dd); }; }, true);
        }
        bool pageFrozen;

        public void Pop()
        {
            if (!InPage || closing) return;
            Action<Dropdown> main = mainFill;
            Slide(() => { fill = main; mainFill = null; PageKeys = null; pageFrozen = false; }, false);
        }

        static FrameworkElement PageHeader(Dropdown d, string title)
        {
            var head = new DockPanel { Height = 32, Margin = new Thickness(0, 0, 0, 4), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var back = Glyph("\uE76B", 12, Theme.Primary);
            back.Margin = new Thickness(8, 0, 8, 0);
            head.Children.Add(back);
            head.Children.Add(Text(title, 14, Theme.Primary, true));
            head.MouseEnter += (s, e) => head.Background = Theme.FillHover;
            head.MouseLeave += (s, e) => head.Background = Brushes.Transparent;
            head.MouseLeftButtonUp += (s, e) => { e.Handled = true; d.Pop(); };
            return new Border { CornerRadius = new CornerRadius(8), Child = head, ClipToBounds = true };
        }

        void Slide(Action swap, bool forward)
        {
            if (morph || !Showing || !IsLoaded || !Motion.On("menus")) { swap(); Refill(); return; }
            int run = ++slideRun;
            double w = width, from = Root.ActualHeight;
            // the picture of what shows now (one bitmap: cheaper than keeping the old rows laid out beside the new)
            var src = PresentationSource.FromVisual(this);
            double sx = src != null ? src.CompositionTarget.TransformToDevice.M11 : 1, sy = src != null ? src.CompositionTarget.TransformToDevice.M22 : 1;
            var bmp = new System.Windows.Media.Imaging.RenderTargetBitmap((int)Math.Ceiling(w * sx), (int)Math.Ceiling(from * sy), 96 * sx, 96 * sy, PixelFormats.Pbgra32);
            bmp.Render(scroller);
            bmp.Freeze();
            var oldMove = new TranslateTransform();
            var old = new System.Windows.Controls.Image { Source = bmp, Width = w, Height = from, Stretch = Stretch.Fill, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, RenderTransform = oldMove, IsHitTestVisible = false };
            Root.Children.Add(old);
            swap();
            Body.Children.Clear();
            try { fill(this); } catch (Exception e) { Log.Write(e); }
            Body.Measure(new Size(width, double.PositiveInfinity));
            double room = SystemParameters.PrimaryScreenHeight - (MenuBar.Current != null ? MenuBar.BarHeight : 0) - 24;
            double to = Math.Min(Body.DesiredSize.Height, room), tall = Math.Max(from, to);
            Root.BeginAnimation(HeightProperty, null);
            Root.Height = tall;
            if (Height < tall + 2 * Shadow) Height = tall + 2 * Shadow;
            scroller.ScrollToTop();
            // the glass and a clip follow the height, frame by frame
            CustomShape = true;
            slideClip.RadiusX = slideClip.RadiusY = Radius;
            slideClip.Rect = new Rect(0, 0, w, from);
            Root.Clip = slideClip;
            CutTo(new Rect(0, 0, w, tall));
            var move = new TranslateTransform(forward ? w : -w * 0.3, 0);
            Body.RenderTransform = move;
            int ms = Motion.Ms("menus", 320);
            var d = TimeSpan.FromMilliseconds(ms);
            move.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(0, d) { EasingFunction = Motion.Standard });
            if (!forward) { Body.Opacity = 0; Body.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(1, d) { EasingFunction = Motion.Standard }); }
            oldMove.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(forward ? -w * 0.3 : w, d) { EasingFunction = Motion.Standard });
            if (forward) old.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(0, d) { EasingFunction = Motion.Standard });
            Glide(run, from, to, ms, () => Root.Children.Remove(old), () =>
            {
                Body.BeginAnimation(OpacityProperty, null); Body.Opacity = 1;
                move.BeginAnimation(TranslateTransform.XProperty, null); Body.RenderTransform = null;
            });
        }

        // The glass and a clip follow the height from `from` to `to`, frame by frame (Motion.Standard), then the window's shape
        // is plain again. gone: run on the last frame or when a newer glide / closing stops this one; done: the last frame only
        double glideShown = -1; // (the height on screen while a glide runs: the next one starts from there, not from its end)
        void Glide(int run, double from, double to, int ms, Action gone, Action done)
        {
            double w = width;
            var clock = Stopwatch.StartNew();
            EventHandler tick = null;
            tick = (s, e) =>
            {
                if (run != slideRun || asleep || closing) { CompositionTarget.Rendering -= tick; glideShown = -1; if (gone != null) gone(); return; }
                double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms), h = from + (to - from) * Motion.Standard.Ease(t);
                glideShown = h;
                slideClip.Rect = new Rect(0, 0, w, h);
                PlaceGlassAt(new Rect(0, 0, w, h), Radius, false);
                if (t < 1) return;
                CompositionTarget.Rendering -= tick;
                glideShown = -1;
                if (gone != null) gone();
                if (done != null) done();
                Root.Height = to;
                Root.Clip = null;
                CustomShape = false;
                PlaceGlassAt(new Rect(0, 0, w, to), Radius); // (and the window's shape: the room below is see- and click-through again)
            };
            CompositionTarget.Rendering += tick;
        }

        // The content changed in place (the Recent page's filter): built again, and the glass glides to the new height instead
        // of jumping (smoothness rule: FLIP, never a jump). Typing fast: each glide starts where the last one is on screen.
        public void RebuildGlide()
        {
            if (asleep || closing || fill == null) return;
            if (morph || !Showing || !IsLoaded || !Motion.On("menus")) { Refill(); return; }
            int run = ++slideRun;
            double w = width, from = glideShown >= 0 ? glideShown : Root.ActualHeight;
            Body.Children.Clear();
            try { fill(this); } catch (Exception e) { Log.Write(e); }
            Body.Measure(new Size(width, double.PositiveInfinity));
            double room = SystemParameters.PrimaryScreenHeight - (MenuBar.Current != null ? MenuBar.BarHeight : 0) - 24;
            double to = Math.Min(Body.DesiredSize.Height, room), tall = Math.Max(from, to);
            if (Math.Abs(to - from) < 1) { Fit(); return; }
            Root.BeginAnimation(HeightProperty, null);
            Root.Height = tall;
            if (Height < tall + 2 * Shadow) Height = tall + 2 * Shadow;
            CustomShape = true;
            slideClip.RadiusX = slideClip.RadiusY = Radius;
            slideClip.Rect = new Rect(0, 0, w, from);
            Root.Clip = slideClip;
            CutTo(new Rect(0, 0, w, tall));
            Glide(run, from, to, Motion.Ms("menus", 220), null, null);
        }

        // Hidden and empty; closed for good after 10 minutes unused
        void Asleep()
        {
            asleep = true;
            if (mainFill != null || slideRun > 0)
            {
                mainFill = null; PageKeys = null; pageFrozen = false; slideRun++;
                if (!morph) { CustomShape = false; Root.Clip = null; Body.RenderTransform = null; Body.BeginAnimation(OpacityProperty, null); Body.Opacity = 1; }
                foreach (var img in Root.Children.OfType<System.Windows.Controls.Image>().ToList()) Root.Children.Remove(img);
            }
            Body.Children.Clear();
            Into = null;
            fill = null;
            ReleaseBackdrop();
            closing = false;
            scroller.ScrollToTop(); // (the next opening starts at the top, not where this one was scrolled)
            // back to small: Fit only grows a morphing window while it's open, so one long Notification Center left it screen-tall
            // (and its GPU surface with it) for every later opening; the next Fit sizes it again before it shows
            Root.Height = double.NaN;
            if (morph) Height = 2 * Shadow + 1; // (the others keep their window's size: see Fit)
            Ended();
            if (idle == null)
            {
                idle = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMinutes(10) };
                idle.Tick += (s, e) => { StopIdle(); if (asleep) Close(); }; // (Closed takes it off the warm list)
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

        // (MenuCheck: a menu built off screen, never shown)
        internal static Dropdown Sample(double width) { return new Dropdown(width); }
        internal static void Unsample(Dropdown d) { try { d.Close(); } catch (Exception e) { Log.Write(e); } }
        internal static void PageSample(Dropdown d, string title, Action<Dropdown> page) { d.Add(PageHeader(d, title)); page(d); } // (a slid-in page, as Push builds it)

        Dropdown(double width)
        {
            GC.KeepAlive(displaysHooked);
            Made++;
            this.width = width;
            GpuSeeThrough = true; // (its spring and growing height were copied by the CPU each frame)
            CacheGlass = true; // (b29: icon flips, slider drags and scrolling ran the glass shader over the whole panel every frame: 20-30 ms frames with the UI thread idle)
            Topmost = true;
            Milk = Look[1];
            Highlight = Look[2];
            Radius = 16;
            Soften = (int)Look[0];
            GlassWidth = width;
            // Long menus (Notification Center, many networks) scroll with the wheel or touchpad; the bar stays hidden like macOS
            scroller = new ScrollViewer { Content = Body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly };
            Root.Children.Add(Theme.Rubber(SmoothScroll.Attach(scroller))); // (eased wheel steps: SmoothScroll.cs)
            Place(null);
            base.Closed += (s, e) => { StopIdle(); spares.Remove(this); Dropdown w; if (key != null && warm.TryGetValue(key, out w) && w == this) warm.Remove(key); Ended(); };
            Deactivated += (s, e) => Dismiss();
            KeyDown += (s, e) => { if (e.Key == Key.Escape) { if (InPage) Pop(); else Dismiss(); } };
            PreviewKeyDown += (s, e) => { if (InPage && PageKeys != null && !(Keyboard.FocusedElement is TextBox)) e.Handled = PageKeys(e.Key); };
            Loaded += (s, e) => { if (parked) return; if (morph) Shape(target); Enter(); };
        }

        // Under its menu bar icon (null: top right)
        void Place(FrameworkElement anchor) { Point p = Spot(anchor); Left = p.X; Top = p.Y; }
        Point Spot(FrameworkElement anchor)
        {
            double sw = SystemParameters.PrimaryScreenWidth, x = sw - 8 - width;
            if (anchor != null && PresentationSource.FromVisual(anchor) != null)
                x = anchor.PointToScreen(new Point(0, 0)).X / (MenuBar.Current != null ? MenuBar.Current.Dpi : App.SystemDpi);
            return new Point(Math.Max(6, Math.Min(sw - width - 6, x)) - Shadow, (MenuBar.Current != null ? MenuBar.BarHeight : 0) + 5 - Shadow);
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
            if (!IsLoaded || !IsVisible || parked || closing || Math.Abs(h - from) < 0.5 || !Motion.On("menus")) { Shape(h); return; } // (parked: it opens at its size)
            int ms = Motion.Ms("menus", 420);
            var ease = Motion.Smooth(ms);
            Stopwatch clock = null; int ticks = 0;
            // the window's own height caps the glide: a screen-tall menu has no room above the glass, and the spring's overshoot
            // put the glass 13 px past the window (nc-widgets' long Notification Center run)
            double cap = double.IsNaN(Root.Height) ? double.MaxValue : Root.Height;
            EventHandler tick = null;
            tick = (s, e) =>
            {
                if (run != shapeRun || !IsVisible || parked) { CompositionTarget.Rendering -= tick; return; }
                if (clock == null) { if (++ticks < 2) return; clock = Stopwatch.StartNew(); } // (from the 2nd frame, like CcLayout.Frames: the 1st draws the new content)
                double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms);
                Shape(Math.Min(cap, from + (h - from) * ease.Progress(t)), false); // (the window's shape was set once, below)
                if (t >= 1) { CompositionTarget.Rendering -= tick; Shape(h); }
            };
            CutTo(new Rect(0, 0, width, Math.Min(cap, Math.Max(from, h) * 1.03 + 2))); // once for the whole glide: the taller of the two, plus the spring's overshoot
            CompositionTarget.Rendering += tick;
        }

        protected override Rect HitArea { get { return morph ? new Rect(0, 0, Root.ActualWidth, shown) : base.HitArea; } }

        // Fills the panel again (after a switch changes, a scan finishes...) and fits its height to the content
        public void Rebuild()
        {
            if (asleep || closing || fill == null || (InPage && pageFrozen)) return; // (closing: a late StatusMenus.Later during the close spring ran the fill's clean-up over a newly opened menu)
            CcPerf.Rebuilds++;
            Refill();
        }
        void Refill()
        {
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
            if (Theme.IPhone && IsVisible && !parked && !closing && was > 0 && Math.Abs(h - was) > 2)
            {
                Height = Math.Max(was, h) + Math.Abs(h - was) * 0.08 + 2 * Shadow; // (room for the spring's overshoot)
                var a = new System.Windows.Media.Animation.DoubleAnimation(was, h, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Spring() };
                a.Completed += (s, e) => { if (n != fits) return; Root.BeginAnimation(HeightProperty, null); Root.Height = h; Height = h + 2 * Shadow; };
                Root.BeginAnimation(HeightProperty, a);
                return;
            }
            Root.BeginAnimation(HeightProperty, null);
            Root.Height = h;
            // The window only grows: resizing a shown window (a parked spare is shown) cost ~10 ms of every opening. The glass,
            // its clip and the clicks follow Root (GlassWindow.PlaceGlass / HitArea), so the room below is see- and click-through.
            double need = h + 2 * Shadow;
            if (!IsLoaded || double.IsNaN(Height) || Height < need) Height = need;
        }
        int fits; // (a newer Fit wins over a spring still running)

        public void Dismiss()
        {
            if (closing || asleep || !IsVisible) return;
            // Debounce the initiating click, independent of how long the close animation takes to settle.
            if (current == this) dismissedAt = Stopwatch.GetTimestamp();
            if (parked && key == "cc") { Park(); return; } // second click before capture: no off-screen morph or activation
            closing = true;
            Action after = () =>
            {
                Dropdown w;
                if (key != null && warm.TryGetValue(key, out w) && w == this) Park(); // (a warm panel: parked, kept)
                else if (!morph && Pooled(key) && spares.Count < SpareCount && !spares.Contains(this)) { Park(); spares.Add(this); } // (a spare for the next menu)
                else Close();
            };
            if (!from.IsEmpty && Motion.On(MotionArea)) MorphTo(from, Motion.Ms(MotionArea, 220), after); // (back into the island it came from)
            else SpringOut(0.97, after);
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
            t.Margin = new Thickness(10, 2, 10, 5); // (5 below: a note that ends the menu keeps the 14 px bottom padding)
            t.TextWrapping = TextWrapping.Wrap; // (a long note wraps instead of being cut at the menu's edge)
            t.TextTrimming = TextTrimming.None;
            return t;
        }

        public static FrameworkElement Line()
        {
            return new Rectangle { Height = 1, Margin = new Thickness(10, 5, 10, 5), Fill = Theme.Faint };
        }

        // A "›" that points down when its section is open, turning between the two (a render transform: no layout). U+2304 isn't in
        // Segoe UI and showed as an empty box. key: the section, so a rebuild that didn't change it doesn't turn it again
        static readonly Dictionary<string, bool> chevrons = new Dictionary<string, bool>();
        public static TextBlock Chevron(string key, bool down, double size)
        {
            var t = Text("›", size, Theme.Secondary, false);
            var r = new RotateTransform(down ? 90 : 0);
            t.RenderTransformOrigin = new Point(0.5, 0.5);
            t.RenderTransform = r;
            bool was;
            if (chevrons.TryGetValue(key, out was) && was != down && Motion.On("menus"))
                r.BeginAnimation(RotateTransform.AngleProperty, new System.Windows.Media.Animation.DoubleAnimation(was ? 90 : 0, down ? 90 : 0, TimeSpan.FromMilliseconds(240)) { EasingFunction = Motion.Standard });
            chevrons[key] = down;
            return t;
        }

        // A menu row: round icon (glyph), name, detail on the right. click = null: not clickable. chevron: a turning "›" after the
        // detail (chevronKey names its section)
        public static Border Row(string glyph, string name, string detail, bool lit, Action click, string chevronKey = null, bool down = false)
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
            if (chevronKey != null)
            {
                var c = Chevron(chevronKey, down, 13);
                c.Margin = new Thickness(5, 0, 0, 0);
                DockPanel.SetDock(c, System.Windows.Controls.Dock.Right);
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

        internal static void KeyboardAction(FrameworkElement element, string name, Action run)
        {
            element.Focusable = true;
            System.Windows.Automation.AutomationProperties.SetName(element, name);
            var template = new ControlTemplate(typeof(Control));
            var outline = new FrameworkElementFactory(typeof(Border));
            outline.SetValue(Border.BorderBrushProperty, Theme.Primary);
            outline.SetValue(Border.BorderThicknessProperty, new Thickness(1));
            outline.SetValue(Border.CornerRadiusProperty, new CornerRadius(5));
            template.VisualTree = outline;
            element.FocusVisualStyle = new Style(typeof(Control)) { Setters = { new Setter(Control.TemplateProperty, template) } };
            element.KeyDown += (s, e) =>
            {
                if (e.Handled || e.OriginalSource != element || e.Key != Key.Enter && e.Key != Key.Space) return;
                e.Handled = true;
                run();
            };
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

        public static void WiFi(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Wifi);
            speed.Stop(); // (Live starts it again while still connected)
            d.Add(Dropdown.Header("Wi-Fi", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Wifi); Later(d, 1200); })));
            if (Radios.Wifi != null && on)
            {
                if (!wifiRead) UseWifi(ReadWifi(adapter)); // (the first opening reads here, once)
                Reread(d, false);
                int bars = nowBars;
                string now = nowName;
                if (now != null && bars >= 0) d.Add(Connected(d, now, bars)); // (the network you're on: a blue card with its live line)
                Networks(d, now);
                if (message != null) d.Add(Dropdown.Info(message));
                if (adapter == null) Find(d);
                else if (!scanning && (DateTime.UtcNow - scanned).TotalSeconds > 15) Scan(d); // (the join page doesn't rebuild from a scan: see Push's frozen)
            }
            Tools(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Network Settings…", "ms-settings:network"));
        }

        // Live ↓/↑ speed and link details under the network you're on. The interface and netsh's details are read once
        // per open off the UI thread; the byte counters are sampled each second only while this menu is open.
        static readonly System.Windows.Threading.DispatcherTimer speed = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        static System.Net.NetworkInformation.NetworkInterface nic;
        static long lastRx, lastTx;
        static DateTime lastAt;
        static string rates, details;
        static TextBlock liveLabel; // the card's line in the current build of the menu (a scan rebuilds it)
        static Dropdown liveFor;

        static void Live(Dropdown d)
        {
            if (liveFor != d)
            {
                liveFor = d;
                nic = null;
                rates = "↓ …  ↑ …";
                details = "";
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    var n = NetTools.Active();
                    string s = Link(NetTools.Details(n));
                    d.Dispatcher.BeginInvoke(new Action(() => { if (liveFor != d) return; nic = n; details = s; ShowLive(); lastAt = DateTime.MinValue; Sample(null, null); }));
                });
            }
            speed.Tick -= Sample;
            speed.Tick += Sample;
            speed.Start();
            d.Closed -= StopLive;
            d.Closed += StopLive;
        }

        // "5 GHz · 867 Mbps" out of netsh's details ("90% · 5 GHz ch 161 · 867 Mbps · 192.168.1.5")
        internal static string Link(string details)
        {
            var parts = (details ?? "").Split(new[] { " · " }, StringSplitOptions.RemoveEmptyEntries);
            var keep = new List<string>();
            foreach (string p in parts)
            {
                if (p.Contains("GHz")) keep.Add(Regex.Replace(p, @"\s*ch\s+\d+", ""));
                else if (p.EndsWith(" Mbps")) keep.Add(p);
            }
            return string.Join(" · ", keep);
        }
        static string LiveText() { return details.Length > 0 ? details + " · " + rates : rates; }
        static void ShowLive() { if (liveLabel != null) liveLabel.Text = LiveText(); }

        // The network you're on: a blue card, white Wi-Fi bars, its name and the live line
        static FrameworkElement Connected(Dropdown d, string name, int bars)
        {
            var white = Brushes.White;
            var icon = BarIcons.Wifi(Math.Max(1, bars));
            BarIcons.Ink(icon, white);
            var circle = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(15), Background = new SolidColorBrush(Color.FromArgb(60, 255, 255, 255)), Margin = new Thickness(0, 0, 10, 0), Child = new Viewbox { Width = 15, Height = 15, Child = icon } };
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(name, 13, white, true));
            if (rates == null) { rates = "↓ …  ↑ …"; details = ""; }
            liveLabel = Dropdown.Text(LiveText(), 11, new SolidColorBrush(Color.FromArgb(220, 255, 255, 255)), false);
            text.Children.Add(liveLabel);
            var dp = new DockPanel();
            DockPanel.SetDock(circle, System.Windows.Controls.Dock.Left);
            dp.Children.Add(circle);
            dp.Children.Add(text);
            Live(d);
            ShowLive();
            return new Border { CornerRadius = new CornerRadius(12), Background = IconColors.Brush(IconColors.Blue), Padding = new Thickness(9, 8, 10, 8), Margin = new Thickness(4, 2, 4, 6), Child = dp };
        }

        static void Sample(object s, EventArgs e)
        {
            long rx, tx;
            DateTime at = DateTime.UtcNow;
            if (nic == null || !NetTools.Bytes(nic, out rx, out tx)) return;
            if (lastAt != DateTime.MinValue)
            {
                double sec = Math.Max(0.1, (at - lastAt).TotalSeconds);
                rates = "↓ " + NetTools.Rate(Math.Max(0, rx - lastRx) / sec) + "  ↑ " + NetTools.Rate(Math.Max(0, tx - lastTx) / sec);
                ShowLive();
            }
            lastRx = rx; lastTx = tx; lastAt = at;
        }

        internal static void StopLive(object s, EventArgs e) { speed.Stop(); nic = null; liveFor = null; liveLabel = null; }

        // Network tools: each runs off the UI thread and shows its result in its row for a few seconds;
        // the ones that drop the connection (Renew, Reset) want a second click
        static readonly Dictionary<string, string> toolStatus = new Dictionary<string, string>();
        static readonly Dictionary<string, TextBlock> toolLabels = new Dictionary<string, TextBlock>();
        const string Confirm = "Click again to confirm", Working = "Working…";

        static Dropdown toolsOpenIn; // folded each time the menu opens; a click on the row unfolds them in this menu

        static void Tools(Dropdown d)
        {
            bool open = toolsOpenIn == d;
            d.Add(Dropdown.Row(null, "Network Tools", null, false, () => { toolsOpenIn = open ? null : d; d.Rebuild(); }, "net-tools", open));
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

        // ---- What the Wi-Fi menu shows, read on a pool thread: the network you're on and the last scan's networks. An opening
        // lays out the last reading at once (the reads were ~30 ms of every opening) and reads again; a change rebuilds it.
        sealed class WifiNet { public WiFiAvailableNetwork Net; public string Ssid; public int Bars; public bool Locked; }
        static string nowName; static int nowBars = -1; static List<WifiNet> wifiNets; static bool wifiRead, wifiReading;
        static Dropdown wifiAskedIn; static int wifiAskedAt;

        static Tuple<string, int, List<WifiNet>> ReadWifi(WiFiAdapter a)
        {
            int bars; string name = Net.Name(out bars);
            List<WifiNet> list = null;
            try
            {
                var report = a != null ? a.NetworkReport : null;
                if (report != null)
                    list = report.AvailableNetworks.Where(n => !string.IsNullOrEmpty(n.Ssid)).GroupBy(n => n.Ssid).Select(g => g.OrderByDescending(n => n.SignalBars).First())
                        .OrderByDescending(n => n.SignalBars).Take(11).Select(n => new WifiNet { Net = n, Ssid = n.Ssid, Bars = n.SignalBars, Locked = Secured(n) }).ToList();
            }
            catch (Exception e) { Log.Write(e); }
            return Tuple.Create(name, bars, list);
        }
        static void UseWifi(Tuple<string, int, List<WifiNet>> r) { nowName = r.Item1; nowBars = r.Item2; wifiNets = r.Item3; wifiRead = true; }
        internal static bool SameNets(IList<string> a, IList<string> b) { return a == null || b == null ? a == b : a.SequenceEqual(b); }
        static List<string> Keys(List<WifiNet> l) { return l == null ? null : l.Select(n => n.Ssid + "|" + n.Bars + "|" + n.Locked).ToList(); }

        // Once per opening (and after each scan: force), on a pool thread
        static void Reread(Dropdown d, bool force)
        {
            if (wifiReading || (!force && wifiAskedIn == d && wifiAskedAt == d.Opening)) return;
            wifiReading = true;
            wifiAskedIn = d; wifiAskedAt = d.Opening;
            int asked = d.Opening;
            WiFiAdapter a = adapter;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Tuple<string, int, List<WifiNet>> r = null;
                try { r = ReadWifi(a); } catch (Exception e) { Log.Write(e); }
                d.Dispatcher.BeginInvoke(new Action(() =>
                {
                    wifiReading = false;
                    if (r == null || (r.Item1 == nowName && r.Item2 == nowBars && SameNets(Keys(r.Item3), Keys(wifiNets)))) return;
                    UseWifi(r);
                    if (d.Still(asked)) d.Rebuild(); // (a page being typed in is frozen: Rebuild leaves it)
                }));
            });
        }

        static void Networks(Dropdown d, string current)
        {
            if (wifiNets == null) { d.Add(Dropdown.Info(scanning || adapter != null ? "Looking for networks…" : "Wi-Fi adapter not available")); return; }
            var nets = wifiNets.Where(n => n.Ssid != current).Take(10).ToList();
            if (nets.Count == 0) { d.Add(Dropdown.Section("Other Networks")); d.Add(Dropdown.Info(scanning ? "Looking for networks…" : "No networks found (Location must be on for apps)")); return; }
            // Networks you've joined before first, like macOS
            var known = nets.Where(n => saved.Contains(n.Ssid)).ToList();
            if (known.Count > 0) { d.Add(Dropdown.Section("Known Networks")); foreach (WifiNet n in known) NetworkRow(d, n); }
            if (known.Count < nets.Count) { d.Add(Dropdown.Section("Other Networks")); foreach (WifiNet n in nets.Except(known)) NetworkRow(d, n); }
        }

        static void NetworkRow(Dropdown d, WifiNet n)
        {
            WiFiAvailableNetwork net = n.Net;
            bool locked = n.Locked;
            string detail = joining == n.Ssid ? "Joining…" : locked ? null : "open";
            Border row = Dropdown.Row(null, n.Ssid, detail, false, () => Join(d, net, null));
            var dp = (DockPanel)row.Child;
            var bars = BarIcons.Wifi(n.Bars);
            BarIcons.Ink(bars, Theme.Primary);
            var vb = new Viewbox { Width = 15, Height = 15, Margin = new Thickness(2, 0, 12, 0), Child = bars };
            DockPanel.SetDock(vb, System.Windows.Controls.Dock.Left);
            dp.Children.Insert(0, vb);
            if (detail == null)
            {
                var lockGlyph = Dropdown.Glyph("\uE72E", 11, Theme.Secondary);
                lockGlyph.Margin = new Thickness(8, 0, 0, 0);
                DockPanel.SetDock(lockGlyph, System.Windows.Controls.Dock.Right);
                dp.Children.Insert(1, lockGlyph);
            }
            row.Padding = new Thickness(8, 5, 10, 5);
            d.Add(row);
        }

        static bool Secured(WiFiAvailableNetwork n)
        {
            var t = n.SecuritySettings.NetworkAuthenticationType;
            return t != NetworkAuthenticationType.Open80211 && t != NetworkAuthenticationType.None;
        }

        // ---- Joining a new secured network: a page slid in over the menu (round 7 v2). The network's name and security, a
        // password field with a show/hide eye, Cancel and Join; a wrong password shakes the field and keeps what was typed;
        // a ring turns while Windows connects; a router with a WPS button gets a hint and "Use WPS". The password lives only in
        // the field (a PasswordBox: kept encrypted in memory, cleared on success, Cancel and close) and goes to Windows, which
        // keeps it in its own Wi-Fi profile. Never logged.
        static System.Windows.Controls.PasswordBox joinBox;
        static string joinFor; // (the network the field belongs to: going back to the same one keeps the text after a wrong password)

        // Saved and open networks join straight away; a new secured one opens the join page (after a quick WPS check, 400 ms at most)
        static void Join(Dropdown d, WiFiAvailableNetwork net, string password)
        {
            if (password == null && Secured(net) && !saved.Contains(net.Ssid))
            {
                message = null;
                int opened = d.Opening;
                bool pushed = false;
                Action<bool> push = wps => { if (pushed || !d.Still(opened)) return; pushed = true; d.Push(net.Ssid, dd => JoinPage(dd, net, wps), true); };
                try { WinRt.Then(adapter.GetWpsConfigurationAsync(net), r => push(r.Status == global::Windows.Devices.WiFi.WiFiWpsConfigurationStatus.Success && r.SupportedWpsKinds.Contains(global::Windows.Devices.WiFi.WiFiWpsKind.PushButton)), () => push(false)); }
                catch (Exception e) { Log.Write(e.Message); push(false); }
                After(400, () => push(false));
                return;
            }
            int asked = d.Opening;
            joining = net.Ssid;
            message = null;
            d.Rebuild();
            Connect(net, password, false, r =>
            {
                joining = null;
                if (r == WiFiConnectionStatus.Success) { saved.Add(net.Ssid); if (d.Still(asked)) d.Dismiss(); return; }
                if (r == WiFiConnectionStatus.InvalidCredential) saved.Remove(net.Ssid); // (its password changed: the next click opens the join page)
                message = JoinError(r, net.Ssid);
                if (d.Still(asked)) d.Rebuild(); // (closed meanwhile: a rebuild restarted the speed timer for good)
            });
        }

        // ConnectAsync, its answer on the UI thread (a failure to start counts as UnspecifiedFailure)
        static void Connect(WiFiAvailableNetwork net, string password, bool wps, Action<WiFiConnectionStatus> then)
        {
            global::Windows.Foundation.IAsyncOperation<WiFiConnectionResult> op;
            try
            {
                op = wps ? adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic, null, null, global::Windows.Devices.WiFi.WiFiConnectionMethod.WpsPushButton)
                    : password == null ? adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic)
                    : adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic, new global::Windows.Security.Credentials.PasswordCredential { Password = password });
            }
            catch (Exception e) { Log.Write(e.Message); then(WiFiConnectionStatus.UnspecifiedFailure); return; }
            WinRt.Then(op, r => then(r.ConnectionStatus), () => then(WiFiConnectionStatus.UnspecifiedFailure));
        }

        internal static string JoinError(WiFiConnectionStatus r, string ssid)
        {
            switch (r)
            {
                case WiFiConnectionStatus.InvalidCredential: return "Wrong password. Check it and try again.";
                case WiFiConnectionStatus.NetworkNotAvailable: return ssid + " is out of range.";
                case WiFiConnectionStatus.Timeout: return "The network didn't answer. Move closer and try again.";
                case WiFiConnectionStatus.UnsupportedAuthenticationProtocol: return "This network needs a sign-in Glass can't do. Use Wi-Fi Settings.";
                case WiFiConnectionStatus.AccessRevoked: return "Glass isn't allowed to use Wi-Fi (Settings > Privacy > Location).";
                default: return "Couldn't join " + ssid + ". Try Wi-Fi Settings.";
            }
        }

        // "WPA2-Personal", "WPA3-Personal", "Open"… (by name: newer Windows versions add values)
        internal static string SecurityName(string authType)
        {
            switch (authType)
            {
                case "None": case "Open80211": return "Open";
                case "Owe": return "Enhanced Open";
                case "SharedKey80211": return "WEP";
                case "Wpa": case "WpaPsk": case "WpaNone": return "WPA";
                case "Rsna": return "WPA2-Enterprise";
                case "RsnaPsk": return "WPA2-Personal";
                case "Wpa3Sae": return "WPA3-Personal";
                case "Wpa3": case "Wpa3Enterprise": case "Wpa3Enterprise192Bits": return "WPA3-Enterprise";
                default: return "Secured";
            }
        }

        static void JoinPage(Dropdown d, WiFiAvailableNetwork net, bool wps)
        {
            d.PageKeys = null;
            if (joinBox == null || joinFor != net.Ssid)
            {
                if (joinBox != null) joinBox.Clear();
                joinBox = new System.Windows.Controls.PasswordBox { Height = 30, FontSize = 13, Padding = new Thickness(10, 0, 34, 0), Background = Brushes.Transparent, Foreground = Theme.Primary,
                    CaretBrush = Theme.Primary, BorderThickness = new Thickness(0), VerticalContentAlignment = VerticalAlignment.Center };
                joinFor = net.Ssid;
            }
            else { var old = joinBox.Parent as Panel; if (old != null) old.Children.Remove(joinBox); }
            var box = joinBox;
            string security = SecurityName(net.SecuritySettings.NetworkAuthenticationType.ToString());
            int asked = d.Opening;

            // the network: its bars, its name, its security
            var bars = BarIcons.Wifi(net.SignalBars);
            BarIcons.Ink(bars, Brushes.White);
            var badge = new Border { Width = 34, Height = 34, CornerRadius = new CornerRadius(17), Background = IconColors.Brush(IconColors.Blue), Margin = new Thickness(0, 0, 10, 0),
                Child = new Viewbox { Width = 16, Height = 16, Child = bars } };
            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var title = Dropdown.Text(net.Ssid, 14, Theme.Primary, true);
            title.TextTrimming = TextTrimming.CharacterEllipsis;
            names.Children.Add(title);
            names.Children.Add(Dropdown.Text(security + " · enter the password", 11.5, Theme.Secondary, false));
            var head = new DockPanel { Margin = new Thickness(8, 2, 8, 10) };
            DockPanel.SetDock(badge, System.Windows.Controls.Dock.Left);
            head.Children.Add(badge);
            head.Children.Add(names);
            d.Add(head);

            // the field: the password, its plain twin while the eye is on, the eye
            var plain = new TextBox { Height = 30, FontSize = 13, Padding = new Thickness(8, 0, 34, 0), Background = Brushes.Transparent, Foreground = Theme.Primary, CaretBrush = Theme.Primary,
                BorderThickness = new Thickness(0), VerticalContentAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
            var eye = Dropdown.Glyph("", 13, Theme.Secondary);
            var eyeHit = new Border { Width = 30, Height = 30, Background = Brushes.Transparent, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Right, Child = eye, ToolTip = "Show password" };
            var shake = new TranslateTransform();
            var fieldGrid = new Grid();
            fieldGrid.Children.Add(box);
            fieldGrid.Children.Add(plain);
            fieldGrid.Children.Add(eyeHit);
            var field = new Border { CornerRadius = new CornerRadius(8), Background = Theme.FillHover, BorderThickness = new Thickness(1), BorderBrush = Brushes.Transparent, Margin = new Thickness(8, 0, 8, 0),
                Child = fieldGrid, RenderTransform = shake, ClipToBounds = true };
            Action<bool> show = on =>
            {
                if (on) { plain.Text = box.Password; plain.Visibility = Visibility.Visible; box.Visibility = Visibility.Collapsed; plain.Focus(); plain.CaretIndex = plain.Text.Length; }
                else { box.Password = plain.Text; plain.Clear(); plain.Visibility = Visibility.Collapsed; box.Visibility = Visibility.Visible; box.Focus(); }
                eye.Text = on ? "" : "";
                eyeHit.ToolTip = on ? "Hide password" : "Show password";
            };
            eyeHit.MouseLeftButtonDown += (s, e) => e.Handled = true;
            eyeHit.MouseLeftButtonUp += (s, e) => { e.Handled = true; show(plain.Visibility != Visibility.Visible); };
            d.Add(field);

            // the line under it: the ring and what's happening, or what went wrong (two lines kept: the page never changes height)
            var ring = Spinner(14);
            ring.Visibility = Visibility.Collapsed;
            ring.Margin = new Thickness(0, 1, 7, 0);
            ring.VerticalAlignment = VerticalAlignment.Top;
            var said = Dropdown.Text(wps ? "Or press the WPS button on the router, then Use WPS." : "", 11.5, Theme.Secondary, false);
            said.TextWrapping = TextWrapping.Wrap;
            var line = new DockPanel { Height = 32, Margin = new Thickness(10, 7, 10, 4) };
            DockPanel.SetDock(ring, System.Windows.Controls.Dock.Left);
            line.Children.Add(ring);
            line.Children.Add(said);
            d.Add(line);

            // Cancel, (Use WPS), Join
            Border join = null, cancel = null, useWps = null;
            Func<string> typed = () => plain.Visibility == Visibility.Visible ? plain.Text : box.Password;
            Action<bool> busy = on =>
            {
                ring.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
                SpinnerRun(ring, on);
                box.IsEnabled = plain.IsEnabled = !on;
                foreach (Border b in new[] { join, useWps }) if (b != null) { b.IsHitTestVisible = !on; b.Opacity = on ? 0.5 : 1; }
                said.Foreground = Theme.Secondary;
            };
            Action<string> fail = text =>
            {
                busy(false);
                said.Text = text;
                said.Foreground = IconColors.Brush(IconColors.Red);
                field.BorderBrush = IconColors.Brush(IconColors.Red);
                if (Motion.On("menus"))
                {
                    var k = new System.Windows.Media.Animation.DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(380) };
                    double[] xs = { -9, 8, -6, 5, -3, 2, 0 };
                    for (int i = 0; i < xs.Length; i++) k.KeyFrames.Add(new System.Windows.Media.Animation.EasingDoubleKeyFrame(xs[i], System.Windows.Media.Animation.KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(380.0 * (i + 1) / xs.Length))));
                    shake.BeginAnimation(TranslateTransform.XProperty, k);
                }
                (plain.Visibility == Visibility.Visible ? (Control)plain : box).Focus();
            };
            Action<bool> go = viaWps =>
            {
                string pw = typed();
                if (!viaWps && pw.Length == 0) { box.Focus(); return; }
                busy(true);
                field.BorderBrush = Brushes.Transparent;
                said.Text = viaWps ? "Waiting for the router's WPS button…" : "Connecting to " + net.Ssid + "…";
                joining = net.Ssid;
                Connect(net, viaWps ? null : pw, viaWps, r =>
                {
                    joining = null;
                    bool here = d.Still(asked) && d.InPage && joinFor == net.Ssid;
                    if (r == WiFiConnectionStatus.Success)
                    {
                        saved.Add(net.Ssid);
                        box.Clear(); plain.Clear(); joinFor = null;
                        if (!here) return;
                        busy(false);
                        said.Text = "Connected";
                        said.Foreground = IconColors.Brush(IconColors.Green);
                        After(700, () => { if (d.Still(asked)) d.Dismiss(); });
                        return;
                    }
                    if (here) fail(JoinError(r, net.Ssid));
                    else message = JoinError(r, net.Ssid); // (gone back to the list: the error shows there)
                });
            };
            box.KeyDown += (s, e) => { if (e.Key == Key.Enter) { e.Handled = true; go(false); } };
            plain.KeyDown += (s, e) => { if (e.Key == Key.Enter) { e.Handled = true; go(false); } };
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(8, 2, 8, 6) };
            cancel = Pill("Cancel", false, () => { box.Clear(); plain.Clear(); joinFor = null; d.Pop(); });
            buttons.Children.Add(cancel);
            if (wps) { useWps = Pill("Use WPS", false, () => go(true)); buttons.Children.Add(useWps); }
            join = Pill("Join", true, () => go(false));
            buttons.Children.Add(join);
            d.Add(buttons);
            // (closed or gone back before the answer: nothing typed stays behind)
            field.Unloaded += (s, e) => { if (!d.InPage || d.Opening != asked) { if (joinFor == net.Ssid && joining == null) { box.Clear(); joinFor = null; } plain.Clear(); SpinnerRun(ring, false); } };
            d.Dispatcher.BeginInvoke(new Action(() => box.Focus()), System.Windows.Threading.DispatcherPriority.Input);
        }

        // A round button for the pages: blue (primary) or plain
        static Border Pill(string text, bool primary, Action click)
        {
            var label = Dropdown.Text(text, 12.5, primary ? Brushes.White : Theme.Primary, true);
            label.VerticalAlignment = VerticalAlignment.Center;
            label.HorizontalAlignment = HorizontalAlignment.Center;
            var b = new Border { Height = 28, MinWidth = 72, CornerRadius = new CornerRadius(14), Padding = new Thickness(14, 0, 14, 1), Margin = new Thickness(6, 0, 0, 0), Cursor = Cursors.Hand,
                Background = primary ? IconColors.Brush(IconColors.Blue) : Theme.FillHover, Child = label };
            Motion.SpringPress(b);
            b.MouseLeftButtonDown += (s, e) => e.Handled = true;
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
            return b;
        }

        // A turning ring (a quarter arc); SpinnerRun starts and stops it (stopped: no clock ticks while hidden)
        static Grid Spinner(double size)
        {
            var g = new Grid { Width = size, Height = size };
            double t = Math.Max(1.5, size / 8), len = Math.PI * (size - t) / t;
            g.Children.Add(new Ellipse { Stroke = Theme.FillHover, StrokeThickness = t });
            g.Children.Add(new Ellipse { Stroke = IconColors.Brush(IconColors.Blue), StrokeThickness = t, StrokeDashArray = new DoubleCollection { len * 0.28, len }, StrokeDashCap = PenLineCap.Round });
            g.RenderTransformOrigin = new Point(0.5, 0.5);
            g.RenderTransform = new RotateTransform();
            return g;
        }
        static void SpinnerRun(Grid g, bool on)
        {
            var r = (RotateTransform)g.RenderTransform;
            if (on && Motion.On("menus")) r.BeginAnimation(RotateTransform.AngleProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 360, TimeSpan.FromMilliseconds(900)) { RepeatBehavior = System.Windows.Media.Animation.RepeatBehavior.Forever });
            else r.BeginAnimation(RotateTransform.AngleProperty, null);
        }

        // ---- Pairing a nearby Bluetooth device: a page slid in over the menu (round 7 v2). The device's name; for a phone or
        // PC the six-digit code big with Pair and Not matching; for a keyboard the code to type on it; a ring while it pairs;
        // errors in plain words (BtConnect.PlainError) with Try Again
        static void PairOpen(Dropdown d, global::Windows.Devices.Enumeration.DeviceInformation dev) { d.Push(dev.Name, dd => PairPage(dd, dev), true); }

        static void PairPage(Dropdown d, global::Windows.Devices.Enumeration.DeviceInformation dev)
        {
            d.PageKeys = null;
            int asked = d.Opening;
            var icon = new Border { Width = 48, Height = 48, CornerRadius = new CornerRadius(24), Background = IconColors.Brush(IconColors.Blue), HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 4, 0, 8), Child = Dropdown.Glyph(DeviceGlyph(dev.Name, Guid.Empty), 20, Brushes.White) };
            d.Add(icon);
            var name = Dropdown.Text(dev.Name, 14, Theme.Primary, true);
            name.HorizontalAlignment = HorizontalAlignment.Center;
            name.TextTrimming = TextTrimming.CharacterEllipsis;
            d.Add(name);
            // the code (space kept for it from the start: the page doesn't change height when it comes)
            var code = new TextBlock { FontFamily = Theme.Text, FontSize = 30, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, HorizontalAlignment = HorizontalAlignment.Center, Height = 44, Margin = new Thickness(0, 8, 0, 0) };
            d.Add(code);
            var ring = Spinner(14);
            ring.Margin = new Thickness(0, 1, 7, 0);
            ring.VerticalAlignment = VerticalAlignment.Top;
            var said = Dropdown.Text("", 11.5, Theme.Secondary, false);
            said.TextWrapping = TextWrapping.Wrap;
            var line = new DockPanel { Height = 34, Margin = new Thickness(14, 2, 14, 6) };
            DockPanel.SetDock(ring, System.Windows.Controls.Dock.Left);
            line.Children.Add(ring);
            line.Children.Add(said);
            d.Add(line);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Height = 30, Margin = new Thickness(0, 0, 0, 6) };
            d.Add(buttons);

            Action<bool> answer = null; // (a code waiting for Pair / Not matching)
            bool refused = false, ended = false;
            Action start = null;
            Action<string, Brush, bool> set = (text, ink, spinning) =>
            {
                said.Text = text;
                said.Foreground = ink ?? Theme.Secondary;
                ring.Visibility = spinning ? Visibility.Visible : Visibility.Collapsed;
                SpinnerRun(ring, spinning);
            };
            Action<string, bool, Action, string, bool, Action> twoButtons = (a, aPrimary, aClick, b, bPrimary, bClick) =>
            {
                buttons.Children.Clear();
                if (a != null) buttons.Children.Add(Pill(a, aPrimary, aClick));
                if (b != null) buttons.Children.Add(Pill(b, bPrimary, bClick));
            };
            start = () =>
            {
                ended = false; refused = false; answer = null;
                code.Text = "";
                buttons.Children.Clear();
                set("Connecting to " + dev.Name + "…", null, true);
                BtConnect.Pair(dev, (pin, confirm, reply) =>
                {
                    if (!d.Still(asked) || ended) { if (reply != null) reply(false); return; }
                    code.Text = Spaced(pin);
                    if (confirm)
                    {
                        answer = reply;
                        set("Check that " + dev.Name + " shows this code.", null, false);
                        twoButtons("Not matching", false, () => { refused = true; buttons.Children.Clear(); set("Not pairing…", null, true); var r = answer; answer = null; if (r != null) r(false); },
                                   "Pair", true, () => { buttons.Children.Clear(); set("Pairing…", null, true); var r = answer; answer = null; if (r != null) r(true); });
                    }
                    else set("Type this code on " + dev.Name + ", then press Enter on it.", null, true);
                }, (ok, status) =>
                {
                    ended = true; answer = null;
                    if (!d.Still(asked) || !d.InPage) return;
                    if (ok)
                    {
                        set("Paired", IconColors.Brush(IconColors.Green), false);
                        buttons.Children.Clear();
                        After(1200, () => { if (d.Still(asked) && d.InPage) d.Pop(); });
                        return;
                    }
                    set(BtConnect.PlainError(status, refused, dev.Name), IconColors.Brush(IconColors.Red), false);
                    twoButtons("Done", false, () => d.Pop(), "Try Again", true, () => start());
                });
            };
            start();
            // (gone back or closed while a code waits: Windows hears "no" at once instead of waiting for its timeout)
            code.Unloaded += (s, e) => { SpinnerRun(ring, false); var r = answer; answer = null; if (r != null) r(false); };
        }

        static void After(int ms, Action a) { var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) }; t.Tick += (s, e) => { t.Stop(); try { a(); } catch (Exception x) { Log.Write(x); } }; t.Start(); }

        // Self-check (BtConnect.Check): the join page's wording and the code spacing
        internal static string JoinCheck()
        {
            if (SecurityName("RsnaPsk") != "WPA2-Personal" || SecurityName("Wpa3Sae") != "WPA3-Personal" || SecurityName("Open80211") != "Open" || SecurityName("Owe") != "Enhanced Open" || SecurityName("Future") != "Secured")
                return "wifi security names";
            if (JoinError(WiFiConnectionStatus.InvalidCredential, "Home") != "Wrong password. Check it and try again." || !JoinError(WiFiConnectionStatus.NetworkNotAvailable, "Home").StartsWith("Home is out")
                || !JoinError(WiFiConnectionStatus.UnspecifiedFailure, "Home").StartsWith("Couldn't join Home")) return "wifi join errors";
            if (Spaced("123456") != "123 456" || Spaced("0042") != "0 0 4 2" || Spaced(null) != "") return "pairing code spacing";
            return null;
        }
        // "123 456"
        internal static string Spaced(string pin)
        {
            if (string.IsNullOrEmpty(pin)) return "";
            return pin.Length == 6 ? pin.Substring(0, 3) + " " + pin.Substring(3) : string.Join(" ", pin.ToCharArray());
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
            WinRt.Then(adapter.ScanAsync(), () => { scanning = false; scanned = DateTime.UtcNow; if (d.Showing) Reread(d, true); }); // (read the new report off the UI thread; a redraw would wipe a password being typed)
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
            int asked = d.Opening;
            t.Tick += (s, e) => { t.Stop(); if (d.Still(asked)) d.Rebuild(); };
            t.Start();
        }

        // ---- Bluetooth: on/off, paired devices (click headphones to connect/disconnect), nearby devices to pair (BtConnect.cs)

        static List<KeyValuePair<string, int>> btLevels = new List<KeyValuePair<string, int>>(); // (BtLevels)
        static DateTime btLevelsAt;

        public static void Bluetooth(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Bt);
            d.Add(Dropdown.Header("Bluetooth", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Bt); Later(d, 1200); })));
            if (on)
            {
                BtConnect.Open(d);
                var levels = BtLevels(d);
                // One row per device (some pair as both classic and LE), connected ones first
                var mine = Glass.Bluetooth.Paired().GroupBy(p => p.Item2).Select(g => g.OrderByDescending(p => p.Item4).First())
                    .OrderByDescending(p => p.Item4).ThenBy(p => p.Item2).ToList();
                d.Add(Dropdown.Section("My Devices"));
                foreach (var p in mine)
                {
                    var dev = p;
                    string status = BtConnect.Status(p.Item1, p.Item4);
                    Border row = Dropdown.Row(DeviceGlyph(p.Item2, p.Item3), p.Item2, status, p.Item4, () => BtConnect.Click(dev.Item1, dev.Item3, dev.Item4));
                    if (status == null && p.Item4) Right(row, ConnectedMark(Level(levels, p.Item2))); // "Connected" in blue, its battery as a ring
                    if (!p.Item4) row.Opacity = 0.6; // not connected: dimmer, like macOS
                    d.Add(row);
                }
                if (mine.Count == 0) d.Add(Dropdown.Info("No paired devices"));
                var names = new HashSet<string>(mine.Select(p => p.Item2), StringComparer.OrdinalIgnoreCase); // (paired devices also advertise over LE)
                var near = BtConnect.Nearby().Where(i => !names.Contains(i.Name)).Take(8).ToList();
                d.Add(Dropdown.Section("Nearby"));
                foreach (var i in near)
                {
                    var dev = i;
                    string status = BtConnect.Status(i.Id, false);
                    Border row = Dropdown.Row(DeviceGlyph(i.Name, Guid.Empty), i.Name, status, false, () => PairOpen(d, dev)); // (the pairing page: round 7 v2)
                    if (status == null) Right(row, Dropdown.Text("Connect", 12, IconColors.Brush(IconColors.Blue), true)); // (one tap pairs and connects)
                    d.Add(row);
                }
                if (near.Count == 0) d.Add(Dropdown.Info("Looking for devices…"));
            }
            else BtConnect.Stop();
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Bluetooth Settings…", "ms-settings:bluetooth"));
        }

        // Battery levels by device name: the last ones read; read again off the UI thread at most every 5 s (the Bluetooth menu
        // rebuilds up to twice a second while it scans), and the menu is built again only when they changed
        static bool btLevelsBusy;
        static List<KeyValuePair<string, int>> BtLevels(Dropdown d)
        {
            if (!btLevelsBusy && (DateTime.UtcNow - btLevelsAt).TotalSeconds > 5)
            {
                btLevelsBusy = true;
                btLevelsAt = DateTime.UtcNow;
                int asked = d.Opening;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    List<KeyValuePair<string, int>> l;
                    try { l = Glass.Bluetooth.Levels(); } catch (Exception e) { Log.Write(e); l = new List<KeyValuePair<string, int>>(); }
                    d.Dispatcher.BeginInvoke(new Action(() =>
                    {
                        btLevelsBusy = false;
                        bool same = l.SequenceEqual(btLevels);
                        btLevels = l;
                        if (!same && d.Still(asked)) d.Rebuild();
                    }));
                });
            }
            return btLevels;
        }
        // name: a Bluetooth device, or an audio output named after one ("Headphones (WH-1000XM5)"); -1 = not known
        static int Level(List<KeyValuePair<string, int>> levels, string name)
        {
            foreach (KeyValuePair<string, int> l in levels)
                if (Glass.Bluetooth.Same(l.Key, name) || (l.Key.Length > 2 && name.IndexOf(l.Key, StringComparison.OrdinalIgnoreCase) >= 0)) return l.Value;
            return -1;
        }

        // The kind of device from its audio role and its name (Windows doesn't hand apps the device class here)
        internal static string DeviceGlyph(string name, Guid box)
        {
            name = name ?? "";
            Func<string, bool> has = r => Regex.IsMatch(name, r, RegexOptions.IgnoreCase);
            if (box != Guid.Empty && BtConnect.Audio.Contains(box) && !has(@"speaker|soundbar|\btv\b")) return "\uE7F6"; // headphones
            if (has(@"head(phone|set)|earbud|\bbuds\b|airpods|\bWH-|\bWF-")) return "\uE7F6";
            if (has(@"controller|gamepad|xbox|dualsense|dualshock|joy-?con")) return "\uE7FC";
            if (has(@"mouse|\bmx (master|anywhere|ergo)|trackball")) return "\uE962";
            if (has(@"keyboard|\bkeys\b")) return "\uE765";
            if (has(@"\btv\b|bravia|television|soundbar")) return "\uE7F4";
            if (has(@"speaker|soundcore|\bjbl\b|\bboom|\bbose\b")) return "\uE7F5";
            if (has(@"phone|galaxy|pixel|redmi|\bS\d{2}( Ultra| Plus|\+|\b)")) return "\uE8EA";
            if (has(@"\bcar\b|toyota|honda|\bbmw\b|ford|mazda|hyundai|\bkia\b|tesla|nissan")) return "\uE804";
            return "\uE702";
        }

        // Something on the right of a row, left of its detail (docked before the name, which fills the rest)
        static void Right(Border row, FrameworkElement e)
        {
            var dp = (DockPanel)row.Child;
            e.Margin = new Thickness(8, 0, 0, 0);
            e.VerticalAlignment = VerticalAlignment.Center;
            DockPanel.SetDock(e, System.Windows.Controls.Dock.Right);
            dp.Children.Insert(dp.Children.Count - 1, e);
        }

        static FrameworkElement ConnectedMark(int level)
        {
            var s = new StackPanel { Orientation = Orientation.Horizontal };
            if (level >= 0) { var r = Ring(level); r.Margin = new Thickness(0, 0, 6, 0); s.Children.Add(r); }
            s.Children.Add(Dropdown.Text("Connected", 12, IconColors.Brush(IconColors.Blue), false));
            return s;
        }

        // A small battery ring: green, yellow under 30%; the level on hover
        internal static FrameworkElement Ring(int pct)
        {
            const double size = 14, th = 2, r = (size - th) / 2, c = size / 2;
            double f = Math.Max(0.02, Math.Min(1, pct / 100.0));
            Brush color = IconColors.Brush(pct < 30 ? IconColors.Yellow : IconColors.Green);
            var g = new Grid { Width = size, Height = size, ToolTip = pct + "%", Background = Brushes.Transparent };
            g.Children.Add(new Ellipse { Stroke = Theme.FillHover, StrokeThickness = th });
            if (f >= 0.999) g.Children.Add(new Ellipse { Stroke = color, StrokeThickness = th });
            else
            {
                double a = f * 2 * Math.PI;
                var fig = new PathFigure { StartPoint = new Point(c, c - r) };
                fig.Segments.Add(new ArcSegment(new Point(c + r * Math.Sin(a), c - r * Math.Cos(a)), new Size(r, r), 0, f > 0.5, SweepDirection.Clockwise, true));
                var geo = new PathGeometry(); geo.Figures.Add(fig); geo.Freeze();
                g.Children.Add(new Path { Data = geo, Stroke = color, StrokeThickness = th, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round });
            }
            return g;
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
                d.Add(ModeColor(Dropdown.Row(ModeGlyph(mode), mode, "Change", false, () => { modesOpenIn = open ? null : d; d.Closed -= ModesClosed; d.Closed += ModesClosed; d.Rebuild(); }, "power-modes", open), mode, true));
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

        internal static bool SetPowerMode(string exe, int slot)
        {
            try { using (var child = Process.Start(new ProcessStartInfo(exe, "--mode " + slot) { UseShellExecute = false, CreateNoWindow = true })) return child != null; }
            catch (Exception e) { Log.Write("power mode: " + e.GetType().Name); return false; }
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

        public static string PowerMode() { return ModeName(Charge.GHelper("performance_mode")); }

        public static string ModeName(int mode)
        {
            switch (mode)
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
            double level = Volume.Level;
            var slider = new PillSlider(level < 0.01 ? "\uE74F" : "\uE767") { Height = 24, Margin = new Thickness(8, 2, 8, 8) }; // (big: 24 px, the speaker inside)
            slider.Set(level, false);
            slider.Changed = v => { Volume.SetSoon(v); slider.Glyph = v < 0.01 ? "\uE74F" : "\uE767"; }; // (set off the UI thread: one per mouse move)
            d.Add(slider);
            d.Add(Dropdown.Section("Output"));
            var levels = BtLevels(d);
            ReadDevices(d);
            foreach (Tuple<string, bool, string> o in outs)
            {
                string id = o.Item3;
                bool phones = Regex.IsMatch(o.Item1, @"head(phone|set)|earbud|\bbuds\b|airpods|\bWH-|\bWF-", RegexOptions.IgnoreCase);
                Border row = Dropdown.Row(phones ? "\uE7F6" : "\uE7F5", o.Item1, o.Item2 ? "\u2713" : null, o.Item2, () => { Volume.SetDefault(id); outs = null; d.Rebuild(); }); // (null: read again now, with the new tick)
                int lv = Level(levels, o.Item1);
                if (lv >= 0) Right(row, Ring(lv)); // (a Bluetooth output's battery)
                d.Add(row);
            }
            // Apps: one row per app playing sound, its icon (click: mute) and a thin slider. The last reading shows at once (read
            // here only on the first opening) and a fresh one comes from a pool thread; a different set of apps rebuilds the menu.
            // System sounds is left out (it is always there: Apps showed on every opening)
            if (appList == null) appList = Volume.ReadApps();
            ReadApps(d);
            List<Volume.AppAudio> apps = appList.Where(a => a.Path != null).ToList();
            if (apps.Count > 0) { d.Add(Dropdown.Section("Apps")); foreach (Volume.AppAudio a in apps) d.Add(AppRow(a)); }
            Input(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Sound Settings…", "ms-settings:sound"));
        }

        static List<Volume.AppAudio> appList; // (kept between openings: their sessions are small, and reading them took 5 ms per opening on the UI thread)
        static bool appReading;
        static Dropdown appAskedIn; static int appAskedAt;
        static void ReadApps(Dropdown d)
        {
            if (appReading || (appAskedIn == d && appAskedAt == d.Opening)) return;
            appReading = true;
            appAskedIn = d; appAskedAt = d.Opening;
            int asked = d.Opening;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<Volume.AppAudio> fresh = null;
                try { fresh = Volume.ReadApps(); } catch (Exception e) { Log.Write(e); }
                d.Dispatcher.BeginInvoke(new Action(() =>
                {
                    appReading = false;
                    if (fresh == null) return;
                    if (AppsKey(fresh) == AppsKey(appList)) { Volume.Release(fresh); return; } // (the same apps: the rows keep theirs)
                    var old = appList;
                    appList = fresh;
                    if (d.Still(asked)) d.Rebuild();
                    Volume.Release(old); // (after the rebuild: no row uses them now)
                }));
            });
        }
        static string AppsKey(List<Volume.AppAudio> l) { return l == null ? "" : string.Join("|", l.Select(a => a.Name + ";" + a.Path + ";" + a.Parts.Count)); }

        // The sound outputs and inputs: the last reading, read again on a pool thread each opening (~5 ms of COM calls)
        static List<Tuple<string, bool, string>> outs, ins;
        static bool devReading;
        static Dropdown devAskedIn; static int devAskedAt;
        static void ReadDevices(Dropdown d)
        {
            if (outs == null || ins == null) { outs = Volume.Devices(false); ins = Volume.Devices(true); } // (first opening, or just switched)
            if (devReading || (devAskedIn == d && devAskedAt == d.Opening)) return;
            devReading = true;
            devAskedIn = d; devAskedAt = d.Opening;
            int asked = d.Opening;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<Tuple<string, bool, string>> o = null, i = null;
                try { o = Volume.Devices(false); i = Volume.Devices(true); } catch (Exception e) { Log.Write(e); }
                d.Dispatcher.BeginInvoke(new Action(() =>
                {
                    devReading = false;
                    if (o == null || i == null || (o.SequenceEqual(outs ?? o) && i.SequenceEqual(ins ?? i))) return;
                    outs = o; ins = i;
                    if (d.Still(asked)) d.Rebuild();
                }));
            });
        }

        // Self-check (CcLayout.CheckLine): the Wi-Fi card's line, device icons, Bluetooth battery matching, the battery ring
        internal static string Check()
        {
            if (Link("90% · 5 GHz ch 161 · 867 Mbps · 192.168.1.5") != "5 GHz · 867 Mbps" || Link(null) != "" || Link("2.4 GHz") != "2.4 GHz")
                return "wifi menu: band and rate line";
            var kinds = new[] { "WH-1000XM5", "\uE7F6", "Xbox Wireless Controller", "\uE7FC", "MX Master 3S", "\uE962", "Keychron Keyboard", "\uE765", "Sony BRAVIA TV", "\uE7F4", "JBL Flip 6", "\uE7F5", "TOYOTA", "\uE804", "Someone's S24 Ultra", "\uE8EA", "Unknown thing", "\uE702" };
            for (int i = 0; i < kinds.Length; i += 2) if (DeviceGlyph(kinds[i], Guid.Empty) != kinds[i + 1]) return "bluetooth menu: icon for device " + (i / 2 + 1);
            var lv = new List<KeyValuePair<string, int>> { new KeyValuePair<string, int>("WH-1000XM5", 80) };
            if (Level(lv, "Headphones (WH-1000XM5)") != 80 || Level(lv, "Speakers (Realtek(R) Audio)") != -1) return "sound menu: Bluetooth battery";
            var low = (Grid)Ring(20); var full = (Grid)Ring(100); var half = (Grid)Ring(50);
            if (low.Children.Count != 2 || full.Children.Count != 2 || !(half.Children[1] is Path)) return "battery ring: shape";
            if (((SolidColorBrush)((Path)low.Children[1]).Stroke).Color != IconColors.Yellow || ((SolidColorBrush)((Path)half.Children[1]).Stroke).Color != IconColors.Green) return "battery ring: colour";
            return LogoMenu.Check();
        }

        // Microphones (click = make it the default), then the default one's mute button and live level
        static readonly System.Windows.Threading.DispatcherTimer meter = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(66) };
        static EventHandler meterTick;

        static void Input(Dropdown d)
        {
            if (ins == null) ReadDevices(d);
            var mics = ins;
            d.Add(Dropdown.Section("Input"));
            foreach (Tuple<string, bool, string> m in mics)
            {
                string id = m.Item3;
                d.Add(Dropdown.Row("", m.Item1, m.Item2 ? "✓" : null, m.Item2, () => { Volume.SetDefault(id); ins = null; d.Rebuild(); }));
            }
            if (mics.Count == 0) { d.Add(Dropdown.Info("No microphone")); meter.Stop(); return; }
            Volume.WatchMic();
            bool muted = Volume.MicMuted;
            var glyph = Dropdown.Glyph(muted ? "" : "", 13, Theme.Primary); // mic off / mic
            var mute = Theme.Hover(new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = glyph, Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 8, 0), ToolTip = "Mute microphone" }, Brushes.Transparent);
            var level = new Border { Height = 6, Width = 0, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left, Background = Theme.OnFill }; // (the sliders' fill colour)
            var track = new Grid { VerticalAlignment = VerticalAlignment.Center, Opacity = muted ? 0.35 : 1 };
            track.Children.Add(new Border { Height = 6, CornerRadius = new CornerRadius(3), Background = Theme.Track });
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

        // An app's icon in a small rounded square (click: mute, dimmed) and its own thin slider; changes apply as you drag
        static FrameworkElement AppRow(Volume.AppAudio a)
        {
            ImageSource img = a.Path != null ? Icons.Get(a.Path, 48) : null;
            FrameworkElement face = a.Name == Friday.Name ? Friday.Logo(15, Theme.Primary)
                : img != null ? new Image { Source = img, Width = 18, Height = 18 } : (FrameworkElement)Dropdown.Glyph("\uE767", 12, Theme.Primary);
            face.HorizontalAlignment = HorizontalAlignment.Center;
            face.VerticalAlignment = VerticalAlignment.Center;
            var icon = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(7), Background = Theme.FillHover, Child = face, Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 10, 0), ToolTip = a.Name };
            Motion.SpringPress(icon);
            bool muted = a.Muted;
            var slider = new PillSlider("") { Height = 12, VerticalAlignment = VerticalAlignment.Center };
            slider.Set(a.Level, false);
            Action<bool> setMute = m => { muted = a.Muted = m; slider.Opacity = icon.Opacity = m ? 0.45 : 1; };
            slider.Opacity = icon.Opacity = muted ? 0.45 : 1;
            icon.MouseLeftButtonUp += (s, e) => { setMute(!muted); e.Handled = true; };
            slider.Changed = v => { a.Level = v; if (muted && v > 0) setMute(false); }; // dragging unmutes, like Windows' mixer
            var dp = new DockPanel { Margin = new Thickness(10, 2, 12, 2) };
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            dp.Children.Add(icon);
            dp.Children.Add(slider);
            return dp;
        }
    }
    // (Control Center: CcLayout.cs)
}
