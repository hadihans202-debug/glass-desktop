// Desktop widgets: Clock, Now Playing, Weather, Calendar, Batteries. Glass cards that live on the desktop
// (above the wallpaper, below your windows), drift a few pixels every 10 minutes so the OLED never sees a
// static image, and can be dragged anywhere (positions are saved).
using System;
using System.Collections.Generic;
using Windows.Devices.Bluetooth;
using Windows.Devices.Enumeration;
using System.Globalization;
using System.Linq;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class Widgets
    {
        public readonly List<WidgetWindow> All = new List<WidgetWindow>();
        public static bool OnTop; // screenshots only
        int drift;
        static readonly int[,] Drift = { { 0, 0 }, { 2, 1 }, { 3, -1 }, { 1, -2 }, { -2, -1 }, { -3, 1 }, { -1, 2 } };

        // Every widget there is: its key, name in the gallery, where it starts, whether it's on at first, its gallery shelf
        public class Kind
        {
            public string Key, Name, Shelf; public Func<WidgetWindow> Make; public double X, Y; public bool On;
            public Kind(string key, string name, Func<WidgetWindow> make, double x, double y, bool on, string shelf) { Key = key; Name = name; Make = make; X = x; Y = y; On = on; Shelf = shelf; }
        }

        public static List<Kind> Kinds()
        {
            double sw = SystemParameters.PrimaryScreenWidth, m = 28, w = 288, top = m + (MenuBar.Current != null ? MenuBar.BarHeight : 0), mid = sw / 2 - w / 2;
            return new List<Kind>
            {
                new Kind("clock", "Clock", () => new ClockWidget(), m, top, true, "Time"),
                new Kind("music", "Now Playing", () => new NowPlayingWidget(), m, top + 150, true, "Media"),
                new Kind("reminders", "Reminders", () => new RemindersWidget(), m, top + 300, true, "Productivity"),
                new Kind("weather", "Weather", () => new WeatherWidget(), sw - m - w, top, true, "Time"),
                new Kind("calendar", "Calendar", () => new CalendarWidget(), sw - m - w, top + 290, true, "Productivity"), // (below the taller weather card)
                new Kind("batteries", "Batteries", () => new BatteriesWidget(), sw - m - w, top + 290 + 360, true, "System"), // (the calendar grew an Up Next list)
                new Kind("system", "System", () => new SystemWidget(), mid, top, false, "System"),
                new Kind("screentime", "Screen Time", () => new ScreenTimeWidget(), mid, top + 150, false, "System"),
                new Kind("worldclock", "World Clock", () => new WorldClockWidget(), mid, top + 320, false, "Time"),
                new Kind("stacks", "Desktop Stacks", () => new DesktopStacksWidget(), mid, top + 480, true, "Productivity"), // (shown by default: the owner asked for it)
            };
        }

        public static bool Enabled(Kind k) { return Settings.On("widget_" + k.Key, k.On); }

        // Dim widgets (Settings): faded while an app is in front, full again on the desktop (macOS). Glass's own
        // windows (Spotlight, a menu) leave them as they are.
        bool dimmed;
        public void Dim(IntPtr front)
        {
            bool dim = false;
            if (Settings.On("dim_widgets", false))
            {
                int pid; Native.GetWindowThreadProcessId(front, out pid);
                if (pid == Native.Pid) return;
                string cls = Native.ClassOf(front);
                dim = front != IntPtr.Zero && cls != "Progman" && cls != "WorkerW";
            }
            dimmed = dim;
            Shade();
        }

        // v3: a widget half under a window dims a little (what shows of it doesn't compete with the window); all of them
        // dim more with "Dim widgets" while an app is in front. Read when the front window changes or a window is moved,
        // minimized or restored (Start), not per frame
        readonly Dictionary<WidgetWindow, double> shade = new Dictionary<WidgetWindow, double>();
        void Shade()
        {
            List<RECT> windows = null;
            foreach (WidgetWindow w in All)
            {
                if (!w.IsVisible || w.Handle == IntPtr.Zero) continue;
                if (windows == null) windows = AppWindows();
                RECT r; Native.GetWindowRect(w.Handle, out r);
                int pad = (int)(GlassWindow.Shadow * w.Dpi);
                double to = dimmed ? 0.45 : Covered(new Rect(r.Left + pad, r.Top + pad, Math.Max(0, r.Right - r.Left - 2 * pad), Math.Max(0, r.Bottom - r.Top - 2 * pad)), windows) >= 0.5 ? 0.72 : 1;
                double was;
                if (!shade.TryGetValue(w, out was)) was = 1;
                if (was == to) continue;
                shade[w] = to;
                w.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(to, Motion.T("widgets", 300)));
            }
        }

        // App windows on screen (physical px), as the Dock's "covered" check sees them. Shared: Dock.Covered (glass-animations'
        // file) can use this instead of its own copy of the same filter
        internal static List<RECT> AppWindows()
        {
            var list = new List<RECT>();
            int self = Native.Pid;
            Native.EnumWindows((h, l) =>
            {
                if (!Native.IsWindowVisible(h) || Native.IsIconic(h) || Native.GetWindow(h, 4) != IntPtr.Zero) return true; // GW_OWNER
                int ex = Native.GetWindowLong(h, Native.GWL_EXSTYLE);
                if ((ex & Native.WS_EX_TOOLWINDOW) != 0 && (ex & Native.WS_EX_APPWINDOW) == 0) return true;
                if (Native.Cloaked(h)) return true;
                string cls = Native.ClassOf(h);
                if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd") return true;
                int pid; Native.GetWindowThreadProcessId(h, out pid);
                if (pid == self) return true;
                RECT r;
                if (Native.DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(RECT))) != 0 && !Native.GetWindowRect(h, out r)) return true; // DWMWA_EXTENDED_FRAME_BOUNDS
                list.Add(r);
                return true;
            }, IntPtr.Zero);
            return list;
        }

        // The share of `spot` under the windows. shortcut: two windows over the same part count it twice (capped at all of
        // it); fine for "half covered", exact union only if that ever matters
        public static double Covered(Rect spot, IEnumerable<RECT> windows)
        {
            double area = spot.Width * spot.Height, hit = 0;
            if (area <= 0) return 0;
            foreach (RECT r in windows)
            {
                double w = Math.Min(r.Right, spot.Right) - Math.Max(r.Left, spot.Left), h = Math.Min(r.Bottom, spot.Bottom) - Math.Max(r.Top, spot.Top);
                if (w > 0 && h > 0) hit += w * h;
            }
            return Math.Min(1, hit / area);
        }

        public void Start()
        {
            piles = ParseStacks(Settings.Get("wstacks", ""), new HashSet<string>(Kinds().Where(k => k.Key != "music" && Enabled(k)).Select(k => k.Key)));
            int order = 0;
            foreach (Kind k in Kinds()) if (Enabled(k)) Create(k, order++);
            var settle = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(125) };
            settle.Tick += (s, e) => { settle.Stop(); Settle(); Shade(); };
            Events.Raised += (ev, h) =>
            {
                if (ev == 0x0B || ev == Native.EVENT_SYSTEM_MINIMIZESTART || ev == Native.EVENT_SYSTEM_MINIMIZEEND) { settle.Stop(); settle.Start(); return; } // a window moved, minimized or came back: what covers the widgets changed
                if (ev != Native.EVENT_SYSTEM_FOREGROUND) return;
                if (Editing) { string cls = Native.ClassOf(h); if (cls == "Progman" || cls == "WorkerW") Edit(false); } // a click on the empty desktop ends edit mode
                settle.Stop();
                settle.Start();
                Dim(h);
            };
            var t = new DispatcherTimer { Interval = TimeSpan.FromMinutes(10) };
            t.Tick += (s, e) =>
            {
                drift = (drift + 1) % Drift.GetLength(0);
                foreach (WidgetWindow x in All) x.Nudge(Drift[drift, 0], Drift[drift, 1]);
            };
            t.Start();
            Settle();
        }

        // A window made for a gallery preview and never shown: gone when the gallery closes (Unhook takes off its handlers)
        internal void Forget(WidgetWindow w) { w.Pause(true); All.Remove(w); w.Close(); }

        // The widget's window, made (hidden) if it isn't yet: the gallery previews its live content
        public WidgetWindow Instance(Kind k)
        {
            WidgetWindow w = All.FirstOrDefault(x => x.Key == k.Key);
            if (w == null) { w = k.Make(); Add(w, k.X, k.Y); }
            return w;
        }

        void Create(Kind k, int order = 0)
        {
            if (Tucked(k.Key)) return; // in a Smart Stack, under the one showing: made when it's flicked to
            WidgetWindow w = Instance(k);
            if (w is NowPlayingWidget || Off) return; // Now Playing shows itself when something plays
            Pile p = PileOf(k.Key);
            if (p != null) w.Dots(p.Keys.Count, p.Keys.IndexOf(k.Key));
            w.Show();
            if (Motion.Rich("widgets_in")) w.Enter("widgets_in", order * 80); // (one after another, 80 ms apart)
        }

        // Added or removed in the gallery: made the first time it's added, then just shown or hidden
        public void Set(Kind k, bool on)
        {
            Settings.Set("widget_" + k.Key, on ? "1" : "0");
            WidgetWindow w = All.FirstOrDefault(x => x.Key == k.Key);
            if (!on && w != null) Leave(w, false); // (out of its stack: the next one in it shows)
            if (w != null) { w.Return(); w.Pause(!on); } // (its content back from the gallery's preview; its timers rest while it's off the desktop)
            if (on && w == null) Create(k);
            else if (w != null && !(w is NowPlayingWidget && on))
            {
                if (on && !Off) { bool was = w.IsVisible; w.Show(); if (!was && Motion.Rich("widgets_in")) w.Enter("widgets_in", 0); } // (a gallery-made widget appears as a new one does)
                else w.Hide();
            }
            if (w is NowPlayingWidget) ((NowPlayingWidget)w).Allowed = on;
            if (w != null) w.Wiggle(on && Editing && w.IsVisible, 0);
            Settle();
            if (Changed != null) Changed();
        }

        public event Action Changed; // a widget was added or removed, or edit mode changed (the open gallery redraws)

        // Added from the gallery: under `cursor` (a drop on the desktop, logical px) or at the next free spot, then shown
        public void Place(Kind k, Point? cursor, double height)
        {
            var want = new Size(WidgetWindow.Sizes[WidgetWindow.SizeOf(k.Key)], height);
            Rect area = Area();
            Point? at = cursor.HasValue ? Clamp(cursor.Value, want, area, new Rect(0, 0, SystemParameters.PrimaryScreenWidth, SystemParameters.PrimaryScreenHeight))
                : FreeSpot(All.Where(x => x.IsVisible && x.Key != k.Key).Select(x => new Rect(x.Left + GlassWindow.Shadow, x.Top + GlassWindow.Shadow, Math.Max(0, x.ActualWidth - 2 * GlassWindow.Shadow), Math.Max(0, x.ActualHeight - 2 * GlassWindow.Shadow))), want, area) ?? new Point(k.X, k.Y);
            if (!at.HasValue) return;
            Point p = at.Value;
            Point home = new Point(p.X - GlassWindow.Shadow, p.Y - GlassWindow.Shadow);
            Settings.Set("pos_" + k.Key + "_x", home.X);
            Settings.Set("pos_" + k.Key + "_y", home.Y);
            WidgetWindow win = All.FirstOrDefault(x => x.Key == k.Key);
            if (win != null) { win.Home = home; win.Left = home.X; win.Top = home.Y; }
            Set(k, true);
        }

        // ---------------------------------------------------------- v3: snap to a grid, Smart Stacks

        public const double Step = 24; // the grid (logical px) a dropped widget's glass snaps to, from the area's top left

        // The nearest grid point for a glass of `size` at `at`, kept whole inside the area
        public static Point Snap(Point at, Size size, Rect area, double step)
        {
            Func<double, double, double, double> one = (v, start, room) =>
            {
                double n = Math.Floor((v - start) / step + 0.5), most = Math.Floor((room - start) / step);
                return start + Math.Max(0, Math.Min(n, most)) * step;
            };
            return new Point(one(at.X, area.Left, area.Right - size.Width), one(at.Y, area.Top, area.Bottom - size.Height));
        }

        static Rect GlassOf(WidgetWindow w) { return new Rect(w.Left + GlassWindow.Shadow, w.Top + GlassWindow.Shadow, Math.Max(0, w.ActualWidth - 2 * GlassWindow.Shadow), Math.Max(0, w.ActualHeight - 2 * GlassWindow.Shadow)); }

        // The faint grid while a widget is dragged (null: gone). One still picture for the drag: no fade, which would
        // redraw a screen-sized see-through window every frame
        SnapGrid grid;
        internal void Grid(WidgetWindow dragged)
        {
            if (dragged == null) { if (grid != null) { grid.Close(); grid = null; } return; }
            if (grid != null || !dragged.IsVisible) return;
            grid = new SnapGrid(Area(), Step);
            grid.Show();
            // just above the desktop, under every widget (else its dots would sit on the others)
            IntPtr below = Native.GetWindow(DesktopHost(), 3), h = new System.Windows.Interop.WindowInteropHelper(grid).Handle; // GW_HWNDPREV: the lowest window over the desktop
            if (!All.Any(x => x.Handle == below)) below = dragged.Handle;
            Native.SetWindowPos(h, below, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
        }

        // Let go after a drag: onto another widget's middle = stacked with it; else glides to the nearest grid point
        internal void Drop(WidgetWindow w)
        {
            Rect g = GlassOf(w);
            Point mid = new Point(g.Left + g.Width / 2, g.Top + g.Height / 2);
            Pile mine = PileOf(w.Key);
            WidgetWindow onto = w is NowPlayingWidget ? null : All.FirstOrDefault(x => x != w && x.IsVisible && !(x is NowPlayingWidget) && (mine == null || !mine.Keys.Contains(x.Key)) && GlassOf(x).Contains(mid));
            if (onto != null) { Join(onto, w); return; }
            Point at = Snap(g.TopLeft, g.Size, Area(), Step);
            Point home = new Point(at.X - GlassWindow.Shadow, at.Y - GlassWindow.Shadow);
            w.Keep(home);
            if (mine != null) foreach (WidgetWindow x in All.Where(x => x != w && mine.Keys.Contains(x.Key))) { x.Keep(home); x.Left = home.X; x.Top = home.Y; } // (the stack moves together)
            Glide(w, home);
            Shifted(w, at.Y + g.Height); // (into a column: the gap above it evens out, cards it now covers move down)
        }

        // ---------------------------------------------------------- b31: one clear gap between cards in a column

        public const double Gap = 12, Chain = 96; // (Chain: 4 grid steps; cards further apart are separate groups)

        // A column keeps one clear gap. at: each card's glass (logical px) as it is now; was: its bottom before this change;
        // h: its height now (-Gap: it just hid, it only passes its place on); free: it may move (else it stays, the others
        // only keep clear of it); bottom: the area's. A free card whose top was within Chain px of the bottom of a card above
        // it (overlapping sideways by a third) sits exactly Gap under it; any other free card is only pushed clear of what's
        // above it. A pushed card stops at `bottom` (then it may overlap: better than under the Dock). The new tops
        public static double[] Column(Rect[] at, double[] was, double[] h, bool[] free, double bottom)
        {
            var top = new double[at.Length];
            var done = new List<int>();
            foreach (int b in Enumerable.Range(0, at.Length).OrderBy(i => at[i].Top).ThenBy(i => i))
            {
                done.Add(b);
                top[b] = at[b].Top;
                if (!free[b]) continue;
                double chained = double.NegativeInfinity, clear = double.NegativeInfinity;
                foreach (int a in done)
                {
                    if (a == b) continue;
                    double side = Math.Min(at[a].Right, at[b].Right) - Math.Max(at[a].Left, at[b].Left);
                    if (side < Math.Min(at[a].Width, at[b].Width) / 3) continue;
                    double under = top[a] + h[a] + Gap;
                    if (at[b].Top - was[a] <= Chain) chained = Math.Max(chained, under);
                    else clear = Math.Max(clear, under);
                }
                double want = Math.Max(double.IsNegativeInfinity(chained) ? at[b].Top : chained, clear);
                top[b] = Math.Max(Math.Min(want, bottom - h[b]), Math.Min(want, at[b].Top)); // (never pushed past the bottom; never lifted for it)
            }
            return top;
        }

        // The card being dragged: no reflow moves it (Reflow would glide it back to its old place under the pointer)
        public static WidgetWindow Dragging;

        // Cards changed since the last pass, with their glass bottoms before (the first change counts; NaN: as it is); one pass per
        // dispatcher turn, so a flick (one hides, the next shows) moves the cards under it once
        readonly Dictionary<WidgetWindow, double> shifted = new Dictionary<WidgetWindow, double>();
        bool reflowQueued;
        void Shifted(WidgetWindow w, double wasBottom)
        {
            if (Off) return;
            if (!shifted.ContainsKey(w)) shifted[w] = wasBottom;
            if (reflowQueued) return;
            reflowQueued = true;
            Dispatcher.CurrentDispatcher.BeginInvoke(DispatcherPriority.Background, new Action(Reflow));
        }

        void Reflow()
        {
            reflowQueued = false;
            double s = GlassWindow.Shadow;
            var cards = All.Where(x => x != Dragging && x.ActualHeight > 2 * s && (x.IsVisible || shifted.ContainsKey(x))).ToList();
            var at = cards.Select(x => new Rect(x.Home.X + s, x.Home.Y + s, x.ActualWidth - 2 * s, x.ActualHeight - 2 * s)).ToArray();
            var was = new double[cards.Count];
            var h = new double[cards.Count];
            var changed = new List<int>();
            for (int i = 0; i < cards.Count; i++)
            {
                if (shifted.ContainsKey(cards[i])) changed.Add(i);
                if (!shifted.TryGetValue(cards[i], out was[i]) || double.IsNaN(was[i])) was[i] = at[i].Bottom;
                h[i] = cards[i].IsVisible ? at[i].Height : -Gap;
            }
            shifted.Clear();
            // only the changed cards' columns, from each one's top down: two cards elsewhere aren't evened out
            var free = Enumerable.Range(0, cards.Count).Select(b => changed.Any(c => at[b].Top >= at[c].Top
                && Math.Min(at[c].Right, at[b].Right) - Math.Max(at[c].Left, at[b].Left) >= Math.Min(at[c].Width, at[b].Width) / 3)).ToArray();
            double[] top = Column(at, was, h, free, Area().Bottom);
            var moves = new Dictionary<WidgetWindow, Point>();
            for (int i = 0; i < cards.Count; i++)
            {
                WidgetWindow w = cards[i];
                if (!w.IsVisible || Math.Abs(top[i] - at[i].Top) < 0.5) continue;
                Point home = new Point(w.Home.X, top[i] - s);
                Pile p = PileOf(w.Key);
                // not saved: its own place (Keep) stays, so it goes back there once there's room (and a restart starts from it)
                foreach (WidgetWindow x in All.Where(x => x == w || (p != null && p.Keys.Contains(x.Key)))) x.Home = home; // (its stack moves with it)
                moves[w] = home;
            }
            if (moves.Count == 0) return;
            GlideAll(moves);
            Settle(); // (lower cards over higher ones: a card's shadow falls under the next card, not on its header)
        }

        // Cards gliding together: one per-frame step moves them all in one DeferWindowPos batch (a WPF Left/Top animation per
        // card cost two SetWindowPos calls per card per frame: 10 of 62 frames over 25 ms with 3 cards)
        [DllImport("user32.dll")] static extern IntPtr BeginDeferWindowPos(int n);
        [DllImport("user32.dll")] static extern IntPtr DeferWindowPos(IntPtr info, IntPtr h, IntPtr after, int x, int y, int cx, int cy, int flags);
        [DllImport("user32.dll")] static extern bool EndDeferWindowPos(IntPtr info);
        static readonly Dictionary<WidgetWindow, Point[]> gliding = new Dictionary<WidgetWindow, Point[]>(); // from, to, now
        static System.Diagnostics.Stopwatch glideClock;
        static int glideMs;

        static void GlideAll(Dictionary<WidgetWindow, Point> moves)
        {
            glideMs = Motion.On("widgets") ? Motion.Ms("widgets", 220) : 0;
            foreach (var m in moves)
            {
                Point[] g;
                Point now = gliding.TryGetValue(m.Key, out g) ? g[2] : new Point(m.Key.Left, m.Key.Top);
                m.Key.BeginAnimation(Window.LeftProperty, null); m.Key.BeginAnimation(Window.TopProperty, null); // (a drop's own glide)
                gliding[m.Key] = new[] { now, m.Value, now };
            }
            if (glideMs <= 0) { GlideStep(null, null); return; }
            foreach (Point[] g in gliding.Values) g[0] = g[2]; // (all restart together from where they are)
            bool running = glideClock != null;
            glideClock = System.Diagnostics.Stopwatch.StartNew();
            if (!running) CompositionTarget.Rendering += GlideStep;
        }

        static void GlideStep(object sender, EventArgs e)
        {
            double t = glideMs <= 0 ? 1 : Math.Min(1, glideClock.ElapsedMilliseconds / (double)glideMs), k = Motion.Decelerate.Ease(t);
            if (Dragging != null) gliding.Remove(Dragging); // (picked up mid-glide: the pointer has it)
            IntPtr batch = BeginDeferWindowPos(gliding.Count);
            foreach (var g in gliding)
            {
                Point[] p = g.Value;
                p[2] = new Point(p[0].X + (p[1].X - p[0].X) * k, p[0].Y + (p[1].Y - p[0].Y) * k);
                if (batch != IntPtr.Zero && g.Key.Handle != IntPtr.Zero)
                    batch = DeferWindowPos(batch, g.Key.Handle, IntPtr.Zero, (int)Math.Round(p[2].X * g.Key.Dpi), (int)Math.Round(p[2].Y * g.Key.Dpi), 0, 0, Native.SWP_NOSIZE | 0x4 | Native.SWP_NOACTIVATE);
            }
            if (batch != IntPtr.Zero) EndDeferWindowPos(batch);
            if (t < 1) return;
            foreach (var g in gliding) { g.Key.Left = g.Value[1].X; g.Key.Top = g.Value[1].Y; } // (WPF's own idea of where it is)
            gliding.Clear();
            if (glideClock != null) { glideClock = null; CompositionTarget.Rendering -= GlideStep; }
        }

        static void Glide(WidgetWindow w, Point to)
        {
            int ms = Motion.On("widgets") ? Motion.Ms("widgets", 220) : 0;
            if (ms <= 0) { w.Left = to.X; w.Top = to.Y; return; }
            var ax = new DoubleAnimation(to.X, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Decelerate, FillBehavior = FillBehavior.Stop };
            var ay = new DoubleAnimation(to.Y, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Decelerate, FillBehavior = FillBehavior.Stop };
            ax.Completed += (s, e) => w.Left = to.X;
            ay.Completed += (s, e) => w.Top = to.Y;
            w.BeginAnimation(Window.LeftProperty, ax);
            w.BeginAnimation(Window.TopProperty, ay);
        }

        // A Smart Stack: widgets sharing one place, one showing (Top); saved as "*clock,weather|..." (* = the one showing)
        public class Pile { public List<string> Keys = new List<string>(); public string Top; }
        List<Pile> piles = new List<Pile>();

        public static List<Pile> ParseStacks(string saved, HashSet<string> known)
        {
            var list = new List<Pile>();
            var seen = new HashSet<string>();
            foreach (string part in (saved ?? "").Split('|'))
            {
                var p = new Pile();
                foreach (string raw in part.Split(','))
                {
                    string k = raw.Trim().TrimStart('*');
                    if (k.Length == 0 || !known.Contains(k) || !seen.Add(k)) continue;
                    p.Keys.Add(k);
                    if (raw.Trim().StartsWith("*")) p.Top = k;
                }
                if (p.Keys.Count < 2) { foreach (string k in p.Keys) seen.Remove(k); continue; } // (one left isn't a stack)
                if (p.Top == null) p.Top = p.Keys[0];
                list.Add(p);
            }
            return list;
        }

        public static string FormatStacks(IEnumerable<Pile> piles)
        {
            return string.Join("|", piles.Select(p => string.Join(",", p.Keys.Select(k => (k == p.Top ? "*" : "") + k))));
        }

        void SaveStacks() { Settings.Set("wstacks", FormatStacks(piles)); }
        Pile PileOf(string key) { return piles.FirstOrDefault(p => p.Keys.Contains(key)); }
        public bool Stacked(string key) { return PileOf(key) != null; }
        bool Tucked(string key) { Pile p = PileOf(key); return p != null && p.Top != key; }
        void Redot(Pile p) { foreach (WidgetWindow x in All) { int i = p == null ? -1 : p.Keys.IndexOf(x.Key); if (i >= 0) x.Dots(p.Keys.Count, i); } }

        // `w` dropped on `onto`: they share onto's place, w showing
        void Join(WidgetWindow onto, WidgetWindow w)
        {
            Leave(w, false);
            Pile p = PileOf(onto.Key);
            if (p == null) { p = new Pile(); p.Keys.Add(onto.Key); piles.Add(p); }
            p.Keys.Add(w.Key);
            p.Top = w.Key;
            SaveStacks();
            Point home = new Point(onto.Left, onto.Top);
            foreach (WidgetWindow x in All.Where(x => p.Keys.Contains(x.Key))) x.Keep(onto.Home);
            Glide(w, home);
            onto.Slide(0, 0, 1, 0, Motion.On("widgets") ? Motion.Ms("widgets", 160) : 1, () => { onto.Hide(); onto.Unslide(); onto.Pause(true); });
            Redot(p);
        }

        // Out of its stack (the next one shows in its place); `place`: shown at the next free spot
        internal void Leave(WidgetWindow w, bool place)
        {
            Pile p = PileOf(w.Key);
            if (p == null) return;
            bool top = p.Top == w.Key;
            p.Keys.Remove(w.Key);
            if (top) p.Top = p.Keys[0];
            if (p.Keys.Count < 2) piles.Remove(p);
            SaveStacks();
            w.Dots(0, 0);
            Redot(p);
            if (top) ShowTop(p, w, 1);
            if (!place) return;
            Point? at = FreeSpot(All.Where(x => x != w && x.IsVisible).Select(GlassOf), new Size(WidgetWindow.Sizes[WidgetWindow.SizeOf(w.Key)], Math.Max(100, w.ActualHeight - 2 * GlassWindow.Shadow)), Area());
            if (at.HasValue) { Point home = new Point(at.Value.X - GlassWindow.Shadow, at.Value.Y - GlassWindow.Shadow); w.Keep(home); Glide(w, home); }
        }

        // The wheel over a stacked widget: the next (dir 1) or previous one slides in. One per 350 ms (a touchpad sends many)
        int lastFlick;
        internal bool Flick(WidgetWindow w, int dir)
        {
            Pile p = PileOf(w.Key);
            if (p == null || p.Top != w.Key) return false;
            if (Environment.TickCount - lastFlick < 350) return true;
            lastFlick = Environment.TickCount;
            p.Top = p.Keys[(p.Keys.IndexOf(w.Key) + dir + p.Keys.Count) % p.Keys.Count];
            SaveStacks();
            Redot(p);
            int ms = Motion.On("widgets") ? Motion.Ms("widgets", 150) : 1;
            w.Slide(0, -14 * dir, 1, 0, ms, () => { w.Hide(); w.Unslide(); w.Pause(true); ShowTop(p, w, dir); });
            return true;
        }

        // The stack's top widget shown where `from` was, sliding in
        void ShowTop(Pile p, WidgetWindow from, int dir)
        {
            Kind k = Kinds().FirstOrDefault(x => x.Key == p.Top);
            if (k == null || Off) return;
            WidgetWindow next = Instance(k);
            next.Return();
            next.Pause(false);
            Point at = next.Home == from.Home ? new Point(from.Left, from.Top) : next.Home; // (from left by a drop elsewhere: the stack's own place)
            next.Left = at.X; next.Top = at.Y;
            next.Dots(p.Keys.Count, p.Keys.IndexOf(p.Top));
            if (!next.IsVisible) next.Show();
            Settle();
            next.Wiggle(Editing, 0);
            if (Motion.On("widgets")) next.Slide(14 * dir, 0, 0, 1, Motion.Ms("widgets", 260), next.Unslide);
        }

        // Where widgets may go: inside the screen's edges, under the menu bar, above the Dock
        static Rect Area()
        {
            double m = 28, top = m + (MenuBar.Current != null ? MenuBar.BarHeight : 0);
            return new Rect(m, top, SystemParameters.PrimaryScreenWidth - 2 * m, Math.Max(100, SystemParameters.PrimaryScreenHeight - top - 110));
        }

        // A drop: the widget's top middle under the pointer, kept whole inside the area (a tall one dropped by the Dock moves
        // up); null off the primary screen (widgets live there only, though the desktop window spans every monitor)
        public static Point? Clamp(Point cursor, Size want, Rect area, Rect screen)
        {
            if (!screen.Contains(cursor)) return null;
            return new Point(Math.Max(area.Left, Math.Min(area.Right - want.Width, cursor.X - want.Width / 2)),
                Math.Max(area.Top, Math.Min(area.Bottom - want.Height, cursor.Y - 16)));
        }

        // The first spot, column by column from the top left, where `want` overlaps no widget (12 px apart); null: no room
        public static Point? FreeSpot(IEnumerable<Rect> taken, Size want, Rect area)
        {
            var busy = taken.Select(r => { r.Inflate(12, 12); return r; }).ToList();
            for (double x = area.Left; x + want.Width <= area.Right; x += 24)
                for (double y = area.Top; y + want.Height <= area.Bottom; y += 24)
                {
                    var r = new Rect(x, y, want.Width, want.Height);
                    if (!busy.Any(b => b.IntersectsWith(r))) return new Point(x, y);
                }
            return null;
        }

        // Edit mode (the gallery's "Edit widgets"): the desktop widgets wiggle with a red remove dot. Ends with Done,
        // a click on the empty desktop, or after 30 s
        public bool Editing { get; private set; }
        DispatcherTimer editEnd;
        public void Edit(bool on)
        {
            if (editEnd == null) { editEnd = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) }; editEnd.Tick += (s, e) => Edit(false); }
            editEnd.Stop();
            if (on) editEnd.Start();
            Editing = on;
            int i = 0;
            foreach (WidgetWindow w in All) w.Wiggle(on && w.IsVisible, i++);
            if (Changed != null) Changed();
        }

        void Add(WidgetWindow w, double x, double y)
        {
            w.Home = new Point(Settings.Num("pos_" + w.Key + "_x", x - GlassWindow.Shadow), Settings.Num("pos_" + w.Key + "_y", y - GlassWindow.Shadow));
            w.Left = w.Home.X; w.Top = w.Home.Y;
            w.BackdropOffset = 0.5 * (All.Count % 10);
            All.Add(w);
            // b31: a card that grows, shrinks, shows or hides moves the cards under it (Reflow)
            w.SizeChanged += (s, e) => { if (e.HeightChanged && w.IsVisible && e.PreviousSize.Height > 0) Shifted(w, w.Home.Y + e.PreviousSize.Height - GlassWindow.Shadow); };
            w.IsVisibleChanged += (s, e) => Shifted(w, w.IsVisible ? double.NaN : w.Home.Y + w.ActualHeight - GlassWindow.Shadow); // (shown: chained by where it is now)
        }

        public static bool Off; // all widgets switched off in Glass's settings (Now Playing stays away too)

        public void ShowAll(bool on)
        {
            Off = !on;
            foreach (WidgetWindow w in All)
                if (!on || !Kinds().Any(k => k.Key == w.Key && Enabled(k))) w.Hide(); // (a gallery-only preview stays hidden)
                else if (Tucked(w.Key)) continue; // (under the one its stack shows)
                else if (!(w is NowPlayingWidget) || ((NowPlayingWidget)w).HasMedia) w.Show();
            if (on) Settle();
        }

        // Keep every widget just above the desktop, so app windows cover them but "show desktop" doesn't
        public void Settle()
        {
            if (OnTop || Off || All.Count == 0 || Capturing()) return;
            IntPtr host = DesktopHost();
            if (host == IntPtr.Zero) return;
            IntPtr above = Native.GetWindow(host, 3); // GW_HWNDPREV
            var mine = new HashSet<IntPtr>(All.Select(w => w.Handle));
            while (above != IntPtr.Zero && mine.Contains(above)) above = Native.GetWindow(above, 3);
            // Inserting after a topmost window can promote a widget into the capture overlay's z-order band.
            if (!SafeAnchor(above, above == IntPtr.Zero ? 0 : Native.GetWindowLong(above, Native.GWL_EXSTYLE))) return;
            const int flags = Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE;
            foreach (WidgetWindow w in All.OrderBy(x => x.Home.Y)) // (each goes just under `above`: the last, lowest on screen, ends on top)
            {
                if (w.Handle == IntPtr.Zero) continue;
                if ((Native.GetWindowLong(w.Handle, Native.GWL_EXSTYLE) & Native.WS_EX_TOPMOST) != 0)
                    Native.SetWindowPos(w.Handle, Native.HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                Native.SetWindowPos(w.Handle, above, 0, 0, 0, 0, flags);
            }
        }

        static bool SafeAnchor(IntPtr window, int style)
        {
            return window != IntPtr.Zero && (style & Native.WS_EX_TOPMOST) == 0;
        }

        // A screenshot tool is in front (widgets aren't restacked then, so one shown now would stay over the apps)
        public static bool Capturing()
        {
            int pid;
            Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
            return CaptureApp(Native.ProcessPath(pid));
        }

        static bool CaptureApp(string path)
        {
            string exe = System.IO.Path.GetFileNameWithoutExtension(path);
            return exe != null && new[] { "ScreenClippingHost", "SnippingTool", "ScreenSketch", "Lightshot", "Lightshot64" }
                .Contains(exe, StringComparer.OrdinalIgnoreCase);
        }

        public static string StackingCheck()
        {
            var window = new IntPtr(1);
            bool ok = CaptureApp("ScreenClippingHost.exe") && CaptureApp("Lightshot.exe") &&
                !CaptureApp("Explorer.exe") && SafeAnchor(window, 0) &&
                !SafeAnchor(window, Native.WS_EX_TOPMOST) && !SafeAnchor(IntPtr.Zero, 0);
            // the gallery's "+ Add": the first free spot, column by column; none when the area is full
            var area = new Rect(28, 60, 1000, 800);
            Point? empty = FreeSpot(new Rect[0], new Size(288, 140), area), below = FreeSpot(new[] { new Rect(28, 60, 288, 140) }, new Size(288, 140), area),
                full = FreeSpot(new[] { area }, new Size(288, 140), area);
            bool spots = empty == new Point(28, 60) && below == new Point(28, 228) && full == null && WidgetWindow.CanRefresh;
            // a drop: a tall widget let go by the Dock moves up to fit; a drop on a second monitor adds nothing
            var screen = new Rect(0, 0, 1100, 950);
            bool drops = Clamp(new Point(500, 840), new Size(360, 350), area, screen) == new Point(320, 510) && Clamp(new Point(1500, 400), new Size(360, 350), area, screen) == null;
            return (ok && spots && drops ? "PASS" : "FAIL") + " widget stacking: ignores screenshots and unsafe z-order anchors; gallery free spots and drops; paused widgets refresh";
        }

        // b31: overlapping cards end 12 px apart; a growing card pushes its column; a hidden one passes its place on;
        // a card in another column, or far below, stays
        public static string GapCheck()
        {
            Func<Rect[], double[], double[], double[]> col = (at, was, h) => Column(at, was, h, at.Select(r => true).ToArray(), double.PositiveInfinity);
            var a = new[] { new Rect(0, 0, 300, 400), new Rect(0, 380, 300, 220), new Rect(0, 590, 300, 200), new Rect(320, 100, 300, 100), new Rect(0, 1000, 300, 100) };
            double[] t = col(a, a.Select(r => r.Bottom).ToArray(), a.Select(r => r.Height).ToArray());
            bool overlap = t[0] == 0 && t[1] == 412 && t[2] == 644 && t[3] == 100 && t[4] == 1000;
            var b = new[] { new Rect(0, 0, 300, 450), new Rect(0, 412, 300, 220) }; // the first grew 400 -> 450
            t = col(b, new[] { 400.0, 632 }, new[] { 450.0, 220 });
            bool grow = t[1] == 462;
            var c = new[] { new Rect(0, 0, 300, 100), new Rect(0, 112, 300, 200), new Rect(0, 324, 300, 100) }; // the middle one hid
            t = col(c, new[] { 100.0, 312, 424 }, new[] { 100.0, -Gap, 100 });
            bool hide = t[2] == 112;
            // b32: a pushed card stops at the area's bottom; a card that may not move (above the change) stays, 24 px gap and all
            t = Column(b, new[] { 400.0, 632 }, new[] { 450.0, 220 }, new[] { true, true }, 650);
            bool clamp = t[1] == 430;
            var d = new[] { new Rect(0, 0, 300, 100), new Rect(0, 124, 300, 100), new Rect(0, 236, 300, 100) };
            t = Column(d, new[] { 100.0, 224, 336 }, new[] { 100.0, 100, 100 }, new[] { false, false, true }, 1000);
            bool still = t[0] == 0 && t[1] == 124 && t[2] == 236;
            return (overlap && grow && hide && clamp && still ? "PASS" : "FAIL") + " widget gaps: overlaps end 12 px apart, a growing card pushes its column, a hidden one closes up, other columns stay, the bottom holds, cards above a change stay";
        }

        public static string V3Check()
        {
            var area = new Rect(28, 60, 1000, 800);
            bool snap = Snap(new Point(45, 75), new Size(288, 140), area, 24) == new Point(52, 84)
                && Snap(new Point(900, 70), new Size(288, 140), area, 24) == new Point(724, 60) // (kept inside on the right)
                && Snap(new Point(10, 10), new Size(288, 140), area, 24) == new Point(28, 60);
            var known = new HashSet<string> { "clock", "weather", "batteries", "calendar" };
            List<Pile> p = ParseStacks("*clock,weather|batteries,*calendar|weather,nope|music,clock", known);
            bool stacks = p.Count == 2 && p[0].Top == "clock" && p[1].Top == "calendar" && FormatStacks(p) == "*clock,weather|batteries,*calendar"
                && ParseStacks("", known).Count == 0 && ParseStacks("clock,weather", known)[0].Top == "clock";
            var spot = new Rect(0, 0, 100, 100);
            var r = new RECT { Left = 50, Top = 0, Right = 300, Bottom = 300 };
            bool cover = Covered(spot, new[] { r }) == 0.5 && Covered(spot, new RECT[0]) == 0 && Covered(spot, new[] { r, r, r }) == 1;
            bool rings = BatteriesWidget.Level(14, false) == BatteriesWidget.Red && BatteriesWidget.Level(15, false) == BatteriesWidget.Yellow
                && BatteriesWidget.Level(29, false) == BatteriesWidget.Yellow && BatteriesWidget.Level(30, false) == Theme.Green && BatteriesWidget.Level(5, true) == Theme.Green;
            DateTime now = new DateTime(2026, 12, 12, 14, 20, 0);
            var hours = Enumerable.Range(0, 48).Select(h => now.Date.AddHours(h)).ToArray();
            bool hero = ClockWidget.FirstHour(hours, now) == 14 && ClockWidget.FirstHour(hours, now.AddDays(5)) < 0
                && ClockWidget.Soon(now.AddMinutes(40), now.AddMinutes(90), now).StartsWith("in 40 min") && ClockWidget.Soon(now.AddMinutes(-5), now.AddMinutes(30), now).StartsWith("Now");
            return (snap && stacks && cover && rings && hero ? "PASS" : "FAIL") + " widgets v3: grid snap, stacks saved, half-covered dims, battery ring colours, hero hours and next event";
        }

        // The window holding the desktop (icons layer): Progman or a WorkerW
        static IntPtr DesktopHost()
        {
            IntPtr progman = Native.FindWindow("Progman", null);
            if (Native.FindWindowEx(progman, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) return progman;
            IntPtr found = IntPtr.Zero;
            Native.EnumWindows((h, l) =>
            {
                if (Native.FindWindowEx(h, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) { found = h; return false; }
                return true;
            }, IntPtr.Zero);
            return found != IntPtr.Zero ? found : progman;
        }
    }

    // The faint dot grid shown while a widget is dragged: click-through, under the widgets, one still picture
    class SnapGrid : Window
    {
        public SnapGrid(Rect area, double step)
        {
            WindowStyle = WindowStyle.None; AllowsTransparency = true; Background = Brushes.Transparent;
            ShowInTaskbar = false; ShowActivated = false; ResizeMode = ResizeMode.NoResize; Focusable = false;
            Left = area.Left - 2; Top = area.Top - 2; Width = area.Width + 4; Height = area.Height + 4;
            var dot = new GeometryDrawing(WidgetWindow.Freeze(new SolidColorBrush(Theme.Light ? Color.FromArgb(70, 0, 0, 0) : Color.FromArgb(90, 255, 255, 255))), null, new EllipseGeometry(new Point(step / 2, step / 2), 1.6, 1.6));
            var tile = new DrawingGroup();
            tile.Children.Add(new GeometryDrawing(Brushes.Transparent, null, new RectangleGeometry(new Rect(0, 0, step, step)))); // (the tile's full size)
            tile.Children.Add(dot);
            var brush = new DrawingBrush(tile) { TileMode = TileMode.Tile, Viewport = new Rect(2 - step / 2, 2 - step / 2, step, step), ViewportUnits = BrushMappingMode.Absolute, Stretch = Stretch.None };
            brush.Freeze();
            Content = new Border { Background = brush, IsHitTestVisible = false };
            SourceInitialized += (s, e) => Native.ToolStyle(new System.Windows.Interop.WindowInteropHelper(this).Handle, true, true);
        }
    }

    public abstract class WidgetWindow : GlassWindow
    {
        public Point Home;
        public abstract string Key { get; }
        protected readonly StackPanel Body = new StackPanel { Margin = new Thickness(18, 14, 18, 16) };
        bool dragged;

        protected WidgetWindow()
        {
            MotionArea = "widgets";
            NoActivate = true;
            GlassWidth = Sizes[SizeOf(Key)];
            SizeToContent = SizeToContent.Height;
            LiveSeconds = 5; // the wallpaper is animated
            // v3: the Control Center's frost (its blur, milk and rim light), rounder; the tint is the Glass colour (GlassWindow)
            Soften = (int)Dropdown.Look[0];
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Radius = 22;
            Topmost = Widgets.OnTop;
            Root.Children.Add(Body);
            // shortcut: shown while lent (music starts with the gallery open), it takes its content back and the gallery's preview goes blank until the gallery redraws
            IsVisibleChanged += (s, e) => { if (IsVisible) { WasShown = true; Return(); } };
            Root.Opacity = 0.9;
            MouseEnter += (s, e) => Fade(Root, 1, 180);
            MouseLeave += (s, e) => Fade(Root, 0.9, 400);
            // A drag shows a faint grid on the desktop (once it really moves) and lets go onto it: snapped to the grid, or
            // onto another widget to stack the two (Widgets.Drop)
            bool dragging = false;
            LocationChanged += (s, e) => { if (dragging && App.Widgets != null) App.Widgets.Grid(this); };
            MouseLeftButtonDown += (s, e) =>
            {
                Point before = new Point(Left, Top);
                dragging = true; Widgets.Dragging = this;
                try { DragMove(); } catch { }
                dragging = false; Widgets.Dragging = null;
                if (App.Widgets != null) App.Widgets.Grid(null);
                if (Math.Abs(Left - before.X) > 2 || Math.Abs(Top - before.Y) > 2)
                {
                    dragged = true;
                    if (App.Widgets != null) App.Widgets.Drop(this);
                    else Keep(new Point(Left, Top));
                }
                else try { OnClick(); } catch (Exception ex) { Log.Write(ex); } // a click, not a drag: open the widget's app
            };
            // A stack: the wheel or a touchpad swipe shows the next widget in it
            MouseWheel += (s, e) => { if (App.Widgets != null && App.Widgets.Flick(this, e.Delta < 0 ? 1 : -1)) e.Handled = true; };
            MouseRightButtonUp += (s, e) =>
            {
                List<GlassMenu.Row> rows = MenuRows() ?? new List<GlassMenu.Row>();
                if (rows.Count > 0) rows.Add(GlassMenu.Row.Line);
                var edit = new List<GlassMenu.Row>();
                string[] sizes = { "Small", "Medium", "Large" };
                for (int i = 0; i < 3; i++) { int sz = i; edit.Add(new GlassMenu.Row((sz == SizeOf(Key) ? "\u2713  " : "      ") + sizes[sz], () => Resize(sz))); }
                edit.Add(GlassMenu.Row.Line);
                edit.Add(new GlassMenu.Row("Edit All Widgets\u2026", WidgetGallery.Open));
                rows.Add(new GlassMenu.Row("Edit Widget", edit));
                if (App.Widgets != null && App.Widgets.Stacked(Key)) rows.Add(new GlassMenu.Row("Remove from Stack", () => App.Widgets.Leave(this, true)));
                rows.Add(new GlassMenu.Row("Remove Widget", Remove));
                MenuAtCursor(rows);
                e.Handled = true;
            };
        }

        // Its place on the desktop, saved
        internal void Keep(Point home)
        {
            Home = home;
            Settings.Set("pos_" + Key + "_x", Home.X);
            Settings.Set("pos_" + Key + "_y", Home.Y);
        }

        void Remove()
        {
            Widgets.Kind k = Widgets.Kinds().FirstOrDefault(x => x.Key == Key);
            if (k != null && App.Widgets != null) App.Widgets.Set(k, false);
        }

        // ---- a Smart Stack's page dots (right edge) and the slide between its widgets: the whole card, by transform
        StackPanel dots;
        internal void Dots(int count, int at)
        {
            if (count < 2) { if (dots != null) dots.Visibility = Visibility.Collapsed; return; }
            if (dots == null) { dots = new StackPanel { HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 7, 0), IsHitTestVisible = false }; Root.Children.Add(dots); }
            dots.Visibility = Visibility.Visible;
            dots.Children.Clear();
            for (int i = 0; i < count; i++) dots.Children.Add(new Ellipse { Width = 5, Height = 5, Margin = new Thickness(0, 2.5, 0, 2.5), Fill = Theme.Primary, Opacity = i == at ? 0.85 : 0.3 });
        }

        TranslateTransform shift;
        internal void Slide(double fromY, double toY, double fromO, double toO, int ms, Action done)
        {
            var frame = (UIElement)Content;
            var group = frame.RenderTransform as TransformGroup;
            if (shift == null && group != null && !group.IsFrozen) { shift = new TranslateTransform(); group.Children.Add(shift); }
            var ease = toO > fromO ? (IEasingFunction)Motion.EmphasizedDecelerate : Motion.Decelerate;
            var fade = new DoubleAnimation(fromO, toO, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
            if (done != null) fade.Completed += (s, e) => done();
            if (shift != null) shift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(fromY, toY, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease });
            frame.BeginAnimation(OpacityProperty, fade);
        }
        internal void Unslide()
        {
            var frame = (UIElement)Content;
            frame.BeginAnimation(OpacityProperty, null);
            frame.Opacity = 1;
            if (shift != null) { shift.BeginAnimation(TranslateTransform.YProperty, null); shift.Y = 0; }
        }

        protected void MenuAtCursor(List<GlassMenu.Row> rows)
        {
            POINT p;
            Native.GetCursorPos(out p);
            GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi), false, true);
        }

        public static T Freeze<T>(T f) where T : Freezable { f.Freeze(); return f; }

        protected virtual void OnClick() { }

        public static readonly double[] Sizes = { 230, 288, 360 }; // small, medium (as designed), large
        public static int SizeOf(string key) { return Math.Max(0, Math.Min(2, (int)Settings.Num("wsize_" + key, 1))); }

        // ---- the gallery's live preview: the widget's own content, lent to the gallery while the widget isn't on the desktop
        internal StackPanel Face { get { return Body; } }
        internal bool WasShown; // on the desktop at least once (else it was made only for a gallery preview)

        // A static event's handler taken off when the window closes (the gallery closes the previews it made and never showed)
        protected void Unhook(Action off) { Closed += (s, e) => off(); }

        int lentAt = -1;
        internal StackPanel Lend() { if (lentAt < 0) { lentAt = Root.Children.IndexOf(Body); Root.Children.Remove(Body); } return Body; }
        internal void Return()
        {
            if (lentAt < 0) return;
            var holder = Body.Parent as Decorator;
            if (holder != null) holder.Child = null;
            if (Body.Parent == null) Root.Children.Insert(Math.Min(lentAt, Root.Children.Count), Body);
            lentAt = -1;
        }

        // Its own timers stop while it's neither on the desktop nor in the open gallery, and tick once when they start again
        // shortcut: only DispatcherTimer fields of the widget class are found; an event (music, calendar) can still redraw a paused one
        List<DispatcherTimer> paused;
        static readonly System.Reflection.FieldInfo TickField = typeof(DispatcherTimer).GetField("Tick", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
        internal static bool CanRefresh { get { return TickField != null && typeof(EventHandler).IsAssignableFrom(TickField.FieldType); } }
        internal void Pause(bool pause)
        {
            if (pause == (paused != null)) return;
            if (pause)
            {
                paused = new List<DispatcherTimer>();
                for (Type t = GetType(); t != null && t != typeof(WidgetWindow); t = t.BaseType)
                    foreach (System.Reflection.FieldInfo f in t.GetFields(System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.DeclaredOnly))
                    {
                        var d = f.FieldType == typeof(DispatcherTimer) ? f.GetValue(this) as DispatcherTimer : null;
                        if (d != null && d.IsEnabled) { d.Stop(); paused.Add(d); }
                    }
                return;
            }
            foreach (DispatcherTimer d in paused)
            {
                d.Start();
                var tick = CanRefresh ? TickField.GetValue(d) as EventHandler : null; // (now: a paused clock would show an old time until its next minute)
                if (tick != null) try { tick(d, EventArgs.Empty); } catch (Exception e) { Log.Write(e); }
            }
            paused = null;
        }

        // Edit mode: a gentle wiggle (at most 30 s) and a red dot that removes it
        RotateTransform wiggle;
        Border removeDot;
        static readonly Brush RemoveRed = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        static bool Editing() { return App.Widgets != null && App.Widgets.Editing; }
        internal void Wiggle(bool on, int order)
        {
            if (!on && wiggle == null && removeDot == null) return;
            if (on && removeDot == null)
            {
                removeDot = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = RemoveRed, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(6), Cursor = Cursors.Hand, ToolTip = "Remove", Child = Glyph("\uE738", 10, Brushes.White) };
                ((TextBlock)removeDot.Child).HorizontalAlignment = HorizontalAlignment.Center;
                removeDot.MouseLeftButtonDown += (s, e) => { e.Handled = true; Remove(); }; // (handled: not a drag)
            }
            if (on && removeDot.Parent == null) Root.Children.Add(removeDot);
            else if (!on && removeDot != null) Root.Children.Remove(removeDot);
            var frame = (UIElement)Content;
            var group = frame.RenderTransform as TransformGroup;
            if (wiggle == null && group != null && !group.IsFrozen) { wiggle = new RotateTransform(); group.Children.Add(wiggle); }
            if (wiggle == null) return;
            if (!on || !Motion.On("widgets")) { wiggle.BeginAnimation(RotateTransform.AngleProperty, null); wiggle.Angle = 0; frame.CacheMode = null; return; }
            // The glass and its shader are drawn once into a cached picture that just turns (not re-rendered every frame)
            frame.CacheMode = new BitmapCache { RenderAtScale = 1, EnableClearType = false };
            var a = new DoubleAnimation(-1, 1, TimeSpan.FromMilliseconds(Motion.Ms("widgets", 280))) { AutoReverse = true, RepeatBehavior = new RepeatBehavior(TimeSpan.FromSeconds(30)), FillBehavior = FillBehavior.Stop, BeginTime = TimeSpan.FromMilliseconds(order % 4 * 70), EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } };
            a.Completed += (s, e) => { if (!Editing()) frame.CacheMode = null; };
            if (!Motion.Rich("widgets")) Motion.Capped(a); // on battery (Settings > Animations "On battery: use the simple animations"): at the live-loop rate; plugged in, full frame rate (measured 26% of one core for its 30 s)
            wiggle.BeginAnimation(RotateTransform.AngleProperty, a);
        }
        public void Resize(int size) { Settings.Set("wsize_" + Key, size); GlassWidth = Sizes[size]; }

        // Right-click: a small glass menu with what fits this widget (none = no menu)
        protected virtual List<GlassMenu.Row> MenuRows() { return null; }

        protected static GlassMenu.Row Row(string text, string target) { return new GlassMenu.Row(text, () => Catalog.Open(target)); }

        public void Nudge(int dx, int dy) { Left = Home.X + dx; Top = Home.Y + dy; }

        protected static TextBlock Text(string s, double size, Brush color, FontWeight weight)
        {
            return new TextBlock { Text = s, FontFamily = size >= 20 ? Theme.Display : Theme.Text, FontSize = size, Foreground = color, FontWeight = weight, TextTrimming = TextTrimming.CharacterEllipsis };
        }

        protected static TextBlock Glyph(string g, double size, Brush color)
        {
            return new TextBlock { Text = g, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = size, Foreground = color, VerticalAlignment = VerticalAlignment.Center };
        }

        protected static TextBlock Header(string s)
        {
            var t = Text(s.ToUpperInvariant(), 11, Theme.Secondary, FontWeights.SemiBold);
            t.Margin = new Thickness(0, 0, 0, 8);
            return t;
        }
    }

    // ---------------------------------------------------------------- Clock

    public class ClockWidget : WidgetWindow
    {
        public override string Key { get { return "clock"; } }
        protected override void OnClick() { Catalog.Open("ms-clock:"); } // Windows Clock
        protected override List<GlassMenu.Row> MenuRows() { return new List<GlassMenu.Row> { Row("Open Clock", "ms-clock:"), Row("Open Weather", "msnweather:"), Row("Date & Time Settings", "ms-settings:dateandtime") }; }
        // v3 hero: "SATURDAY 12", a big thin time, the weather now with high/low and the next hours, then NEXT: the next
        // Google Calendar event. Weather: what the Weather widget or the menu bar last read (read here only if neither did)
        readonly TextBlock date = Text("", 12.5, Theme.Secondary, FontWeights.SemiBold);
        readonly TextBlock time = Text("", 66, Theme.Primary, FontWeights.Thin);
        readonly Border weather = new Border(), next = new Border();
        readonly DispatcherTimer tick = new DispatcherTimer();
        string drawn; // what the weather and next lines show (redrawn only when it changes)

        public ClockWidget()
        {
            time.Margin = new Thickness(-4, -8, 0, -6);
            Body.Children.Add(date);
            Body.Children.Add(time);
            Body.Children.Add(weather);
            Body.Children.Add(next);
            tick.Tick += (s, e) => Update();
            Media.Changed += Glow;
            IconColors.Changed += Glow;
            Unhook(() => { Media.Changed -= Glow; IconColors.Changed -= Glow; });
            Update();
        }

        // A faint album glow while music plays; otherwise, with Settings > General "Icon Colours" > Clock, the sky's colour
        // now (blue by day, warm at sunrise and sunset, deep blue at night); else the Glass colour like every widget
        void Glow()
        {
            if (Media.Playing) { ArtColors.Tint(Sheet, Radius, 0.6); return; }
            if (!IconColors.On("clock")) { ArtColors.Tint(Sheet, Radius, 0); return; }
            TimeSpan rise = TimeSpan.FromHours(7), set = TimeSpan.FromHours(19), r, s;
            if (Weather.Last != null && TimeSpan.TryParse(Weather.Last.Sunrise, out r) && TimeSpan.TryParse(Weather.Last.Sunset, out s)) { rise = r; set = s; }
            ArtColors.Tint(Sheet, Radius, Weather.Sky(DateTime.Now.TimeOfDay, rise, set), 0.5);
        }

        void Update()
        {
            TimeZoneInfo.ClearCachedData(); // (once a minute: a new time zone shows without restarting Glass)
            DateTime now = DateTime.Now;
            bool h24 = CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.StartsWith("H");
            time.Text = now.ToString(h24 ? "HH:mm" : "h:mm", CultureInfo.CurrentCulture);
            date.Text = now.ToString("dddd d", CultureInfo.CurrentCulture).ToUpper(CultureInfo.CurrentCulture);
            Fetch();
            Weather.Report r = Weather.Last;
            Calendar.Event e = Calendar.Upcoming;
            string want = (r != null ? r.GetHashCode() + "@" + now.Hour : "") + "|" + (e != null ? e.Title + Soon(e.Start, e.End, now) : "") + "|" + SizeOf(Key);
            if (want != drawn) { drawn = want; weather.Child = r != null ? Sky(r, h24) : null; next.Child = e != null ? Next(e, now) : null; }
            if (now.Minute % 10 == 0 || tick.Interval == TimeSpan.Zero) Glow(); // (the sky moves slowly: every 10 minutes)
            tick.Interval = TimeSpan.FromSeconds(60 - now.Second + 0.2); // wake once a minute, on the minute
            tick.Start();
        }

        // No fresh weather from the others (Weather widget off, no menu bar weather): read it here, every 30 minutes
        bool fetching;
        void Fetch()
        {
            if (fetching || Settings.Get("weather_city", "").Length == 0 || (Weather.Last != null && DateTime.UtcNow - Weather.LastAt < TimeSpan.FromMinutes(35))) return;
            fetching = true;
            double lat = Settings.Num("weather_lat", 0), lon = Settings.Num("weather_lon", 0);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Weather.Report got = Weather.Fetch(lat, lon);
                Dispatcher.BeginInvoke(new Action(() => { fetching = false; if (got != null) { Weather.Keep(got); Update(); } }));
            });
        }

        // The weather now (symbol, temperature, words, H/L) and the next hours
        FrameworkElement Sky(Weather.Report r, bool h24)
        {
            var box = new StackPanel { Margin = new Thickness(0, 10, 0, 0) };
            var line = new DockPanel();
            var hl = Text("H:" + r.High[0] + "\u00B0  L:" + r.Low[0] + "\u00B0", 12.5, Theme.Secondary, FontWeights.Normal);
            hl.VerticalAlignment = VerticalAlignment.Center;
            DockPanel.SetDock(hl, System.Windows.Controls.Dock.Right);
            line.Children.Add(hl);
            var now = new StackPanel { Orientation = Orientation.Horizontal };
            var sym = Text(Weather.Symbol(r.Code), 17, Theme.Primary, FontWeights.Normal);
            sym.FontFamily = new FontFamily("Segoe UI Symbol");
            sym.Margin = new Thickness(0, 0, 6, 0);
            now.Children.Add(sym);
            now.Children.Add(Text(r.Temp + "\u00B0 ", 15, Theme.Primary, FontWeights.SemiBold));
            var words = Text(Weather.Describe(r.Code), 13, Theme.Secondary, FontWeights.Normal);
            words.VerticalAlignment = VerticalAlignment.Center;
            now.Children.Add(words);
            line.Children.Add(now);
            box.Children.Add(line);
            DateTime cityNow = DateTime.UtcNow + r.Offset;
            int k0 = r.Hours != null && r.HourTemps != null ? FirstHour(r.Hours, cityNow) : -1;
            if (k0 < 0) return box;
            int cols = new[] { 4, 5, 6 }[SizeOf(Key)];
            var hours = new UniformGrid { Columns = cols, Margin = new Thickness(0, 9, 0, 0) };
            for (int i = 0; i < cols && k0 + i < Math.Min(r.HourTemps.Length, r.HourCodes.Length); i++)
            {
                int k = k0 + i;
                var col = new StackPanel();
                var hn = Text(i == 0 ? "Now" : r.Hours[k].ToString(h24 ? "HH" : "h tt", CultureInfo.CurrentCulture), 11, Theme.Secondary, FontWeights.SemiBold);
                var hs = Text(Weather.Symbol(r.HourCodes[k]), 15, Theme.Primary, FontWeights.Normal);
                hs.FontFamily = new FontFamily("Segoe UI Symbol");
                hs.Margin = new Thickness(0, 2, 0, 1);
                var ht = Text(r.HourTemps[k] + "\u00B0", 12, Theme.Primary, FontWeights.SemiBold);
                foreach (TextBlock tb in new[] { hn, hs, ht }) { tb.HorizontalAlignment = HorizontalAlignment.Center; col.Children.Add(tb); }
                hours.Children.Add(col);
            }
            box.Children.Add(hours);
            return box;
        }

        // The hour slot that holds `now` (the forecast's hours are the city's clock), -1 if the forecast doesn't reach it
        public static int FirstHour(DateTime[] hours, DateTime now)
        {
            DateTime slot = now.Date.AddHours(now.Hour);
            return Array.IndexOf(hours, slot);
        }

        // "in 40 min", "Now · until 3:00 PM", "at 4:30 PM"
        public static string Soon(DateTime start, DateTime end, DateTime now)
        {
            if (start <= now) return "Now \u00B7 until " + end.ToString("t", CultureInfo.CurrentCulture);
            double m = (start - now).TotalMinutes;
            return m < 60 ? Calendar.InMin(m) : "at " + start.ToString("t", CultureInfo.CurrentCulture);
        }

        // NEXT: a colour bar, the event, when
        static FrameworkElement Next(Calendar.Event e, DateTime now)
        {
            var box = new StackPanel { Margin = new Thickness(0, 12, 0, 0) };
            var head = Text("NEXT", 11, Theme.Secondary, FontWeights.SemiBold);
            head.Margin = new Thickness(0, 0, 0, 5);
            box.Children.Add(head);
            var row = new DockPanel();
            var bar = new Border { Width = 3.5, CornerRadius = new CornerRadius(2), Background = Theme.Accent, Margin = new Thickness(0, 1, 9, 1) };
            DockPanel.SetDock(bar, System.Windows.Controls.Dock.Left);
            row.Children.Add(bar);
            var words = new StackPanel();
            words.Children.Add(Text(e.Title, 13.5, Theme.Primary, FontWeights.SemiBold));
            words.Children.Add(Text(Soon(e.Start, e.End, now), 12, Theme.Secondary, FontWeights.Normal));
            row.Children.Add(words);
            box.Children.Add(row);
            return box;
        }
    }

    // ---------------------------------------------------------------- Calendar

    public class CalendarWidget : WidgetWindow
    {
        public override string Key { get { return "calendar"; } }
        protected override void OnClick() { Catalog.Open("ms-actioncenter:"); } // Windows' calendar (no calendar app installed)
        protected override List<GlassMenu.Row> MenuRows() { return new List<GlassMenu.Row> { Row("Open Calendar", "ms-actioncenter:"), Row("Date & Time Settings", "ms-settings:dateandtime") }; }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMinutes(5) };
        DateTime shown, month; // today when last drawn; the month on show (its 1st)
        DateTime? picked; // a clicked day: its events show in place of Up Next
        Ellipse glow; // today's soft halo; breathes (10 fps) only while the mouse is over the widget
        static readonly Brush Red = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        static readonly Brush Halo = Freeze(new RadialGradientBrush(Color.FromArgb(150, 255, 69, 58), Color.FromArgb(0, 255, 69, 58)));

        public CalendarWidget()
        {
            tick.Tick += (s, e) => { if (DateTime.Today != shown) Build(0); }; // a new day: back to this month (see Build)
            tick.Start();
            Action read = () => Build(0);
            Calendar.Changed += read;
            Unhook(() => Calendar.Changed -= read);
            MouseEnter += (s, e) => Breathe(true);
            MouseLeave += (s, e) => Breathe(false);
            Build(0);
        }

        void Flip(int dir) { month = month.AddMonths(dir); picked = null; Build(dir); }

        // dir: the month just flipped forward (1) or back (-1): the days slide in from that side
        void Build(int dir)
        {
            CultureInfo ci = CultureInfo.CurrentCulture;
            // A new day: back to this month, no day picked (here, not in the tick: the calendar's own redraw could come first)
            if (shown != default(DateTime) && DateTime.Today != shown) { month = default(DateTime); picked = null; }
            shown = DateTime.Today;
            if (month.Year < 2) month = new DateTime(shown.Year, shown.Month, 1);
            Body.Children.Clear();
            if (glow != null) glow.BeginAnimation(OpacityProperty, null); // (the old month's halo: its endless pulse kept running, and kept the old grid alive)
            glow = null;
            var head = new DockPanel { Margin = new Thickness(2, 0, 0, 6) };
            var next = Arrow("\uE76C", 1);
            var prev = Arrow("\uE76B", -1);
            DockPanel.SetDock(next, System.Windows.Controls.Dock.Right); DockPanel.SetDock(prev, System.Windows.Controls.Dock.Right);
            head.Children.Add(next); head.Children.Add(prev);
            head.Children.Add(Text(month.ToString(month.Year == shown.Year ? "MMMM" : "MMMM yyyy", ci).ToUpperInvariant(), 12, Red, FontWeights.SemiBold));
            Body.Children.Add(head);

            // A narrow column of ISO week numbers, then the seven days
            var grid = new Grid { Background = Brushes.Transparent };
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
            for (int i = 0; i < 7; i++) grid.ColumnDefinitions.Add(new ColumnDefinition());
            DayOfWeek first = ci.DateTimeFormat.FirstDayOfWeek;
            for (int i = 0; i < 7; i++)
            {
                var t = Text(ci.DateTimeFormat.GetShortestDayName((DayOfWeek)(((int)first + i) % 7)).Substring(0, 1), 11, Theme.Secondary, FontWeights.SemiBold);
                t.HorizontalAlignment = HorizontalAlignment.Center;
                Put(grid, t, 0, i + 1);
            }
            DateTime d0 = month.AddDays(-(((int)month.DayOfWeek - (int)first + 7) % 7)); // the first row's first day
            int rows = ((month - d0).Days + DateTime.DaysInMonth(month.Year, month.Month) + 6) / 7;
            var busy = new HashSet<DateTime>();
            foreach (Calendar.Event e in Calendar.Between(d0, d0.AddDays(rows * 7)))
                for (DateTime x = e.Start.Date; x < e.End; x = x.AddDays(1)) busy.Add(x);
            for (int r = 0; r < rows; r++)
            {
                // A row's week is its Thursday's (with Sunday or Saturday first, the row's other days are mostly in it too)
                DateTime thu = d0.AddDays(r * 7 + ((int)DayOfWeek.Thursday - (int)first + 7) % 7);
                var wk = Text(IsoWeek(thu).ToString(), 10, Theme.Faint, FontWeights.Normal);
                wk.Margin = new Thickness(0, 6, 0, 0);
                Put(grid, wk, r + 1, 0);
                for (int c = 0; c < 7; c++)
                {
                    DateTime d = d0.AddDays(r * 7 + c);
                    if (d.Month == month.Month) Put(grid, Day(d, busy.Contains(d)), r + 1, c + 1);
                }
            }
            grid.MouseWheel += (s, e) => { Flip(e.Delta < 0 ? 1 : -1); e.Handled = true; };
            Body.Children.Add(new Border { ClipToBounds = true, Child = grid });
            if (dir != 0)
            {
                var move = new TranslateTransform();
                grid.RenderTransform = move;
                var slide = new DoubleAnimation(dir * 40, 0, Motion.T("widgets", 260)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
                var fade = new DoubleAnimation(0, 1, Motion.T("widgets", 260));
                Timeline.SetDesiredFrameRate(slide, 30); Timeline.SetDesiredFrameRate(fade, 30); // (each frame redraws the whole see-through widget)
                move.BeginAnimation(TranslateTransform.XProperty, slide);
                grid.BeginAnimation(OpacityProperty, fade);
            }

            // Up Next (or the clicked day's events)
            List<Calendar.Event> list;
            if (picked != null) list = Calendar.Between(picked.Value, picked.Value.AddDays(1));
            else { DateTime now = DateTime.Now; list = Calendar.Between(now, now.AddDays(70)); }
            if (picked == null && list.Count == 0) { Breathe(IsMouseOver); return; }
            var more = new StackPanel { Margin = new Thickness(2, 10, 0, 0) };
            more.Children.Add(Header(picked != null ? picked.Value.ToString("dddd, MMM d", ci) : "Up Next"));
            int max = picked != null ? 4 : 3;
            foreach (Calendar.Event e in list.Take(max)) more.Children.Add(Line(e, picked == null));
            if (list.Count > max) more.Children.Add(Text("+" + (list.Count - max) + " more", 11.5, Theme.Secondary, FontWeights.Normal));
            if (list.Count == 0) more.Children.Add(Text("No events", 12.5, Theme.Secondary, FontWeights.Normal));
            Body.Children.Add(more);
            Breathe(IsMouseOver);
        }

        static void Put(Grid g, UIElement e, int row, int col)
        {
            while (g.RowDefinitions.Count <= row) g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            Grid.SetRow(e, row); Grid.SetColumn(e, col);
            g.Children.Add(e);
        }

        public static int IsoWeek(DateTime thursday) { return CultureInfo.InvariantCulture.Calendar.GetWeekOfYear(thursday, CalendarWeekRule.FirstFourDayWeek, DayOfWeek.Monday); }

        // A day: today circled red (with a soft halo), a dot when it has events; a click shows its events below
        FrameworkElement Day(DateTime d, bool busy)
        {
            bool today = d == shown;
            var cell = new Grid { Height = 30, Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var face = new Grid { Height = 26, VerticalAlignment = VerticalAlignment.Top };
            if (today)
            {
                glow = new Ellipse { Width = 32, Height = 32, Margin = new Thickness(-3), Fill = Halo, Opacity = 0.6, IsHitTestVisible = false };
                face.Children.Add(glow);
                face.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Red });
            }
            else if (picked == d) face.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Theme.FillHover });
            var t = Text(d.Day.ToString(), 12.5, today ? Brushes.White : Theme.Primary, today || picked == d ? FontWeights.SemiBold : FontWeights.Normal);
            t.HorizontalAlignment = HorizontalAlignment.Center; t.VerticalAlignment = VerticalAlignment.Center;
            face.Children.Add(t);
            cell.Children.Add(face);
            if (busy) cell.Children.Add(new Ellipse { Width = 4, Height = 4, Fill = today ? Red : Theme.Secondary, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 1) });
            cell.MouseLeftButtonDown += (s, e) => { e.Handled = true; picked = picked == d ? (DateTime?)null : d; Build(0); }; // (handled: not a drag)
            return cell;
        }

        // An event: a thin coloured bar, its title, and when
        static FrameworkElement Line(Calendar.Event e, bool upNext)
        {
            CultureInfo ci = CultureInfo.CurrentCulture;
            string when = e.Start.ToString("t", ci);
            if (upNext && e.Start <= DateTime.Now) when = "Now";
            else if (upNext && e.Start.Date != DateTime.Today) when = e.Start.ToString("ddd", ci) + " " + when;
            var row = new DockPanel { Margin = new Thickness(0, 0, 0, 5) };
            var bar = new Border { Width = 3, CornerRadius = new CornerRadius(1.5), Background = Theme.Accent, Margin = new Thickness(0, 1, 8, 1) };
            var time = Text(when, 11.5, Theme.Secondary, FontWeights.Normal);
            time.Margin = new Thickness(8, 1, 0, 0);
            DockPanel.SetDock(bar, System.Windows.Controls.Dock.Left); DockPanel.SetDock(time, System.Windows.Controls.Dock.Right);
            row.Children.Add(bar); row.Children.Add(time); row.Children.Add(Text(e.Title, 12.5, Theme.Primary, FontWeights.Normal));
            return row;
        }

        Border Arrow(string glyph, int dir)
        {
            var g = Glyph(glyph, 10, Theme.Secondary);
            g.HorizontalAlignment = HorizontalAlignment.Center;
            var b = new Border { Width = 22, Height = 18, CornerRadius = new CornerRadius(5), Background = Brushes.Transparent, Cursor = Cursors.Hand, Child = g };
            b.MouseEnter += (s, e) => b.Background = Theme.FillHover;
            b.MouseLeave += (s, e) => b.Background = Brushes.Transparent;
            b.MouseLeftButtonDown += (s, e) => { e.Handled = true; Flip(dir); }; // (handled: not a drag)
            return b;
        }

        void Breathe(bool on)
        {
            if (glow == null) return;
            if (!on || !Motion.On("widgets")) { glow.BeginAnimation(OpacityProperty, null); return; } // (Settings > Animations: a still halo)
            var a = new DoubleAnimation(0.3, 1, TimeSpan.FromSeconds(1.4)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase() };
            Timeline.SetDesiredFrameRate(a, 10);
            glow.BeginAnimation(OpacityProperty, a);
        }
    }

    // ---------------------------------------------------------------- Batteries

    public class BatteriesWidget : WidgetWindow
    {
        public override string Key { get { return "batteries"; } }
        protected override void OnClick() { Catalog.Open("ms-settings:batterysaver"); }
        protected override List<GlassMenu.Row> MenuRows() { return new List<GlassMenu.Row> { Row("Battery Settings", "ms-settings:batterysaver"), Row("Bluetooth Settings", "ms-settings:bluetooth") }; }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(60) };

        public BatteriesWidget()
        {
            tick.Tick += (s, e) => { if (Body.IsVisible) Read(); }; // (Body: also while it's lent to the gallery's preview)
            tick.Start();
            Build(new List<KeyValuePair<string, int>>());
            Read();
        }

        // The Bluetooth read walks the devices (tens of ms): in the background, then drawn
        bool reading;
        void Read()
        {
            if (reading) return;
            reading = true;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                List<KeyValuePair<string, int>> levels = Bluetooth.Levels();
                Dispatcher.BeginInvoke(new Action(() => { reading = false; Build(levels); }));
            });
        }

        // v3: a ring per device, the % under it; yellow under 30%, red under 15%, green while charging
        void Build(List<KeyValuePair<string, int>> levels)
        {
            Body.Children.Clear();
            Body.Children.Add(Header("Batteries"));
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            var rings = new UniformGrid { Columns = SizeOf(Key) == 0 ? 3 : 4 };
            rings.Children.Add(Ring("\uE7F8", "This laptop", (int)Math.Round(ps.BatteryLifePercent * 100), ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online));
            foreach (KeyValuePair<string, int> d in levels)
            {
                string n = d.Key.ToLowerInvariant();
                string glyph = d.Key == "Controller" ? "\uE7FC" : n.Contains("mouse") ? "\uE962" : n.Contains("keyboard") ? "\uE765" : n.Contains("pen") ? "\uEDC6" : "\uE7F6";
                rings.Children.Add(Ring(glyph, d.Key, d.Value, false));
            }
            Body.Children.Add(rings);
        }

        public static readonly Brush Yellow = Freeze(new SolidColorBrush(Color.FromRgb(255, 214, 10))), Red = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        public static Brush Level(int pct, bool charging) { return charging || pct >= 30 ? Theme.Green : pct >= 15 ? Yellow : Red; }

        static FrameworkElement Ring(string glyph, string name, int pct, bool charging)
        {
            pct = Math.Max(0, Math.Min(100, pct));
            const double c = 23, r = 19.5;
            var g = new Grid { Width = 2 * c, Height = 2 * c, HorizontalAlignment = HorizontalAlignment.Center };
            g.Children.Add(new Path { Data = Freeze(new EllipseGeometry(new Point(c, c), r, r)), Stroke = Theme.Fill, StrokeThickness = 4.5 });
            g.Children.Add(new Path { Data = Stack.Arc(pct / 100.0, r, c), Stroke = Level(pct, charging), StrokeThickness = 4.5, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round });
            var mark = Glyph(charging ? "\uE945" : glyph, 15, Theme.Primary);
            mark.HorizontalAlignment = HorizontalAlignment.Center;
            g.Children.Add(mark);
            var col = new StackPanel { Margin = new Thickness(0, 2, 0, 2), ToolTip = name + (charging ? ", charging" : ""), Background = Brushes.Transparent };
            col.Children.Add(g);
            var p = Text(pct + "%", 12, Theme.Primary, FontWeights.SemiBold);
            p.HorizontalAlignment = HorizontalAlignment.Center;
            p.Margin = new Thickness(0, 5, 0, 0);
            col.Children.Add(p);
            return col;
        }
    }

    // Battery levels Windows reads from connected Bluetooth devices (same as Settings > Bluetooth)
    public static class Bluetooth
    {
        [StructLayout(LayoutKind.Sequential)] struct DevInfo { public int Size; public Guid ClassGuid; public int DevInst; public IntPtr Reserved; }
        [StructLayout(LayoutKind.Sequential)] struct PropKey { public Guid Fmtid; public uint Pid; public PropKey(string g, uint pid) { Fmtid = new Guid(g); Pid = pid; } }
        [DllImport("setupapi.dll", CharSet = CharSet.Unicode)] static extern IntPtr SetupDiGetClassDevsW(IntPtr cls, string enumerator, IntPtr parent, int flags);
        [DllImport("setupapi.dll")] static extern bool SetupDiEnumDeviceInfo(IntPtr set, int i, ref DevInfo info);
        [DllImport("setupapi.dll")] static extern bool SetupDiGetDevicePropertyW(IntPtr set, ref DevInfo info, ref PropKey key, out uint type, byte[] buf, int size, out int need, int flags);
        [DllImport("setupapi.dll")] static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);
        static PropKey BatteryKey = new PropKey("104EA319-6EE2-4701-BD47-8DDBF425BBE5", 2);
        static PropKey NameKey = new PropKey("a45c254e-df1c-4efd-8020-67d146a850e0", 14);

        public static List<KeyValuePair<string, int>> Levels()
        {
            var list = new List<KeyValuePair<string, int>>();
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            try
            {
                foreach (string bus in new[] { "BTHENUM", "BTHLE" })
                {
                    IntPtr set = SetupDiGetClassDevsW(IntPtr.Zero, bus, IntPtr.Zero, 0x2 | 0x4);
                    if (set == IntPtr.Zero || set == new IntPtr(-1)) continue;
                    try
                    {
                        var info = new DevInfo { Size = Marshal.SizeOf(typeof(DevInfo)) };
                        for (int i = 0; SetupDiEnumDeviceInfo(set, i, ref info); i++)
                        {
                            uint type; int need; var b = new byte[4];
                            if (!SetupDiGetDevicePropertyW(set, ref info, ref BatteryKey, out type, b, 4, out need, 0) || need < 1 || b[0] > 100) continue;
                            var nb = new byte[512];
                            string name = SetupDiGetDevicePropertyW(set, ref info, ref NameKey, out type, nb, nb.Length, out need, 0) && need > 2 ? Encoding.Unicode.GetString(nb, 0, need - 2) : null;
                            if (string.IsNullOrWhiteSpace(name)) continue;
                            name = System.Text.RegularExpressions.Regex.Replace(name, @"\s+(Hands-Free( AG)?|Avrcp Transport|Stereo)$", "").Trim();
                            if (System.Text.RegularExpressions.Regex.IsMatch(name, "controller|gamepad", System.Text.RegularExpressions.RegexOptions.IgnoreCase)) name = "Controller";
                            if (seen.Add(name)) list.Add(new KeyValuePair<string, int>(name, b[0]));
                        }
                    }
                    finally { SetupDiDestroyDeviceInfoList(set); }
                }
            }
            catch (Exception e) { Log.Write(e); }
            return OnlyConnected(list);
        }

        // Which paired devices are connected right now, from Windows' Bluetooth device watcher. Needed because Windows
        // keeps the last battery level of paired devices that are switched off, so Levels() alone listed them as
        // connected. A device that connects shows in the Now Bar (with its battery once Windows has read it).
        static readonly Dictionary<string, string> names = new Dictionary<string, string>(); // device id -> name
        static readonly HashSet<string> on = new HashSet<string>(); // ids connected now
        static readonly Dictionary<string, Guid> boxes = new Dictionary<string, Guid>(); // id -> container id (finds the device's audio endpoints)
        public static event Action Changed; // a paired device connected, disconnected, was added or removed (on the UI thread)
        static bool ready; // both watchers finished their first listing (what's connected at start isn't "new")
        static int listed;
        static readonly List<DeviceWatcher> watchers = new List<DeviceWatcher>(); // (kept referenced, or they'd stop)

        public static void Watch()
        {
            try
            {
                foreach (string aqs in new[] { BluetoothDevice.GetDeviceSelectorFromPairingState(true), BluetoothLEDevice.GetDeviceSelectorFromPairingState(true) })
                {
                    DeviceWatcher w = DeviceInformation.CreateWatcher(aqs, new[] { "System.Devices.Aep.IsConnected", "System.Devices.Aep.ContainerId" }, DeviceInformationKind.AssociationEndpoint);
                    w.Added += (x, d) => { Seen(d.Id, d.Name, d.Properties); Tell(); };
                    w.Updated += (x, u) => Seen(u.Id, null, u.Properties);
                    w.Removed += (x, u) => { lock (names) { names.Remove(u.Id); on.Remove(u.Id); boxes.Remove(u.Id); } Tell(); };
                    w.EnumerationCompleted += (x, o) => { lock (names) if (++listed == 2) ready = true; };
                    watchers.Add(w);
                    w.Start();
                }
            }
            catch (Exception e) { Log.Write("bluetooth watch: " + e.Message); }
        }

        static void Seen(string id, string name, IReadOnlyDictionary<string, object> props)
        {
            object v, box;
            if (props != null && props.TryGetValue("System.Devices.Aep.ContainerId", out box) && box is Guid) lock (names) boxes[id] = (Guid)box;
            if (props == null || !props.TryGetValue("System.Devices.Aep.IsConnected", out v) || !(v is bool)) { if (name != null) lock (names) names[id] = name; return; }
            string fresh = null;
            bool was;
            lock (names)
            {
                if (name != null) names[id] = name;
                was = on.Contains(id);
                if ((bool)v) on.Add(id); else on.Remove(id);
                if ((bool)v && !was && ready) names.TryGetValue(id, out fresh);
            }
            if (fresh != null) App.Wpf.Dispatcher.BeginInvoke(new Action(() => Announce(fresh)));
            if (was != (bool)v) Tell();
        }

        static void Tell() { Action c = Changed; if (c != null) App.Wpf.Dispatcher.BeginInvoke(c); }

        // Paired devices for the Bluetooth menu: id, name, container id, connected now
        public static List<Tuple<string, string, Guid, bool>> Paired()
        {
            lock (names) return names.Select(p => { Guid g; boxes.TryGetValue(p.Key, out g); return Tuple.Create(p.Key, p.Value, g, on.Contains(p.Key)); }).ToList();
        }

        // Shown a moment after connecting, once Windows has the battery level
        static void Announce(string name)
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            t.Tick += (s, e) =>
            {
                t.Stop();
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    int level = -1;
                    foreach (KeyValuePair<string, int> d in Levels()) if (Same(d.Key, name)) level = d.Value;
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => { if (NowBar.Current != null) NowBar.Current.Connected(name, level); }));
                });
            };
            t.Start();
        }

        // Levels() names ("WH-1000XM5", "Controller") against the watcher's ("WH-1000XM5", "Xbox Wireless Controller")
        public static bool Same(string level, string device)
        {
            if (string.IsNullOrEmpty(level) || string.IsNullOrEmpty(device)) return false; // ("x".IndexOf("") is 0: an unnamed device took every battery level)
            if (level == "Controller") return System.Text.RegularExpressions.Regex.IsMatch(device, "controller|gamepad", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
            return device.IndexOf(level, StringComparison.OrdinalIgnoreCase) >= 0 || level.IndexOf(device, StringComparison.OrdinalIgnoreCase) >= 0;
        }

        // Only the connected ones (until the watcher has its first list, everything Windows reports)
        static List<KeyValuePair<string, int>> OnlyConnected(List<KeyValuePair<string, int>> list)
        {
            lock (names)
            {
                if (!ready) return list;
                var now = on.Where(names.ContainsKey).Select(id => names[id]).ToList();
                return list.Where(d => now.Any(n => Same(d.Key, n))).ToList();
            }
        }
    }

    // ---------------------------------------------------------------- Weather (Open-Meteo, no account)

    public class WeatherWidget : WidgetWindow
    {
        public override string Key { get { return "weather"; } }
        // Clicks: the city's name switches to the second city, a day shows that day up top (again: back to today); both
        // are handled on the element itself (see Show). The rest opens Windows' Weather. No city yet: asks for one.
        protected override void OnClick()
        {
            if (Settings.Get("weather_city", "").Length == 0) return; // (no city yet: its two buttons ask)
            Catalog.Open("msnweather:");
        }
        protected override List<GlassMenu.Row> MenuRows()
        {
            var rows = new List<GlassMenu.Row> { Row("Open Weather", "msnweather:"), new GlassMenu.Row("Use My Location", UseLocation), new GlassMenu.Row("Change City…", () => Weather.AskCity(0)) };
            bool two = Settings.Get("weather_city2", "").Length > 0;
            rows.Add(new GlassMenu.Row(two ? "Change Second City…" : "Add a Second City…", () => Weather.AskCity(1)));
            if (two) rows.Add(new GlassMenu.Row("Remove Second City", () => { Settings.Set("weather_city2", ""); ShowCity(0); }));
            return rows;
        }
        int slot, openDay = -1; // the city shown (0 or the second, 1); the day whose details are open
        public void ShowCity(int s) { slot = s; openDay = -1; Refresh(); }
        public static WeatherWidget Current;
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMinutes(30) };
        bool rainTold; // the Now Bar announced the rain that's coming (once per spell)

        public WeatherWidget()
        {
            Current = this;
            IconColors.Changed += Refresh;
            Unhook(() => { IconColors.Changed -= Refresh; if (Current == this) Current = null; });
            tick.Tick += (s, e) => Refresh();
            tick.Start();
            Refresh();
        }

        public void Refresh()
        {
            if (slot == 1 && Settings.Get("weather_city2", "").Length == 0) slot = 0; // (removed meanwhile)
            string sfx = slot == 0 ? "" : "2", city = Settings.Get("weather_city" + sfx, "");
            if (city.Length == 0) { ShowSetup(); return; }
            double lat = Settings.Num("weather_lat" + sfx, 0), lon = Settings.Num("weather_lon" + sfx, 0);
            int asked = slot;
            // a refresh of what's showing (Settings > Animations "Widget refresh"): three dots while it loads (2nd), or
            // the content dips and comes back once the new numbers are in (1st)
            bool again = Body.Children.Count > 0 && IsVisible && Motion.Rich("widget_refresh");
            Action<bool> dots = again && Motion.Style("widget_refresh") == 1 ? Motion.Dots(Body, "widget_refresh", Theme.Secondary) : null;
            if (dots != null) dots(true);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Weather.Report r = Weather.Fetch(lat, lon);
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (dots != null) dots(false);
                    if (again && dots == null && r != null && asked == slot) Motion.Dip(Body, "widget_refresh", 0.35, 450);
                    // Offline (e.g. right after sign-in, before Wi-Fi): say so and try again in 2 minutes, not 30
                    tick.Interval = TimeSpan.FromMinutes(r != null ? 30 : 2);
                    if (asked != slot) return; // (switched meanwhile)
                    if (r != null) { if (slot == 0) Weather.Keep(r); Show(city, r); } // (the menu bar keeps the first city)
                    else if (Body.Children.Count == 0) { Body.Children.Add(Header("Weather")); Body.Children.Add(Text(city + ": weather unavailable", 14, Theme.Primary, FontWeights.Normal)); }
                }));
            });
        }

        // No city yet: the owner picks once. Windows' location (only when that button is pressed: that's the OK, and the
        // place is read once, not followed), or a typed city (looked up by name, no IP lookup)
        void ShowSetup(string note = null)
        {
            Body.Children.Clear();
            Body.Children.Add(Header("Weather"));
            var t = Text(note ?? "Show the weather where you are?", 14, Theme.Primary, FontWeights.SemiBold);
            t.TextWrapping = TextWrapping.Wrap;
            Body.Children.Add(t);
            var buttons = new WrapPanel { Margin = new Thickness(0, 10, 0, 0) };
            buttons.Children.Add(Pill("\uE81D", "Use My Location", true, UseLocation));
            buttons.Children.Add(Pill("\uE721", "Type a City", false, () => Weather.AskCity(0)));
            Body.Children.Add(buttons);
        }

        static Border Pill(string glyph, string text, bool main, Action run)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            Brush ink = main ? Brushes.White : Theme.Primary;
            var g = Glyph(glyph, 12, ink);
            g.Margin = new Thickness(0, 0, 6, 0);
            row.Children.Add(g);
            row.Children.Add(Text(text, 12.5, ink, FontWeights.SemiBold));
            var b = new Border { Child = row, CornerRadius = new CornerRadius(14), Padding = new Thickness(11, 6, 12, 6), Margin = new Thickness(0, 0, 8, 6), Background = main ? Theme.Accent : Theme.Fill, Cursor = Cursors.Hand };
            b.MouseLeftButtonDown += (s, e) => { e.Handled = true; run(); }; // (handled: not a drag of the widget)
            return b;
        }

        void UseLocation()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("Weather"));
            Body.Children.Add(Text("Finding where you are\u2026", 14, Theme.Secondary, FontWeights.Normal));
            Action failed = () => ShowSetup("Windows didn't share the location (Settings > Privacy > Location). Type a city instead?");
            try
            {
                WinRt.Then(global::Windows.Devices.Geolocation.Geolocator.RequestAccessAsync(), access =>
                {
                    if (access != global::Windows.Devices.Geolocation.GeolocationAccessStatus.Allowed) { failed(); return; }
                    var g = new global::Windows.Devices.Geolocation.Geolocator { DesiredAccuracy = global::Windows.Devices.Geolocation.PositionAccuracy.Default };
                    WinRt.Then(g.GetGeopositionAsync(), pos =>
                    {
                        var at = pos.Coordinate.Point.Position;
                        Settings.Set("weather_city", "My Location");
                        Settings.Set("weather_lat", at.Latitude);
                        Settings.Set("weather_lon", at.Longitude);
                        ShowCity(0);
                    }, failed);
                }, failed);
            }
            catch (Exception e) { Log.Write(e); failed(); }
        }

        void Show(string city, Weather.Report r)
        {
            Body.Children.Clear();
            int d = openDay > 0 && openDay < r.High.Length ? openDay : 0; // the day shown up top: today, or the forecast day clicked
            // The forecast's first day is the city's today (not this PC's: a second city can be a day behind or ahead)
            DateTime day0 = r.Hours != null && r.Hours.Length > 0 ? r.Hours[0].Date : (DateTime.UtcNow + r.Offset).Date;
            int code = d == 0 ? r.Code : r.Codes[d];
            var top = new DockPanel();
            var big = Text((d == 0 ? r.Temp : r.High[d]) + "°", 44, Theme.Primary, FontWeights.Light);
            big.Margin = new Thickness(-2, -8, 0, -4);
            DockPanel.SetDock(big, System.Windows.Controls.Dock.Left);
            top.Children.Add(big);
            top.Children.Add(new WeatherIcon { Code = code, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center });
            var name = new StackPanel { Orientation = Orientation.Horizontal, Background = Brushes.Transparent, HorizontalAlignment = HorizontalAlignment.Left };
            name.Children.Add(Text(city, 14, Theme.Primary, FontWeights.SemiBold));
            if (Settings.Get("weather_city2", "").Length > 0) // which of the two cities (click the name to switch)
            {
                var dots = Text(slot == 0 ? "\u25CF \u25CB" : "\u25CB \u25CF", 7, Theme.Secondary, FontWeights.Normal);
                dots.Margin = new Thickness(8, 2, 0, 0);
                name.Children.Add(dots);
            }
            // (handled here, not in OnClick: the window's drag/open handler never sees it. One city: nothing to switch to)
            name.MouseLeftButtonDown += (s, e) => { e.Handled = true; if (Settings.Get("weather_city2", "").Length > 0) ShowCity(1 - slot); else Weather.AskCity(1); }; // (one city: add a second)
            Body.Children.Add(name);
            Body.Children.Add(top);
            Body.Children.Add(Text((d == 0 ? "" : day0.AddDays(d).ToString("dddd", CultureInfo.CurrentCulture) + "  \u00B7  ") + Weather.Describe(code) + "   H:" + r.High[d] + "°  L:" + r.Low[d] + "°", 12.5, Theme.Secondary, FontWeights.Normal));
            // The glass takes the sky's colour at the city's time of day; rain due within the hour gets a line (and the Now Bar says it once)
            DateTime cityNow = DateTime.UtcNow + r.Offset;
            TimeSpan rise, set;
            // (v3: only with Settings > General "Icon Colours" > Weather widget; else the Glass colour like every widget)
            if (IconColors.On("weather_card") && TimeSpan.TryParse(r.Sunrise, out rise) && TimeSpan.TryParse(r.Sunset, out set)) ArtColors.Tint(Sheet, Radius, Weather.Card(code, cityNow.TimeOfDay, rise, set), 0.7);
            else ArtColors.Tint(Sheet, Radius, 0);
            int rain = Weather.RainIn(r.WetNow, cityNow, r.Slots, r.Rain);
            if (rain >= 0)
            {
                var line = Text("☂  " + Weather.RainLine(rain), 12.5, Theme.Primary, FontWeights.SemiBold);
                line.FontFamily = new FontFamily("Segoe UI Variable Text, Segoe UI Symbol");
                line.Margin = new Thickness(0, 4, 0, 0);
                if (d == 0) Body.Children.Add(line);
                if (!rainTold && slot == 0 && NowBar.Current != null) NowBar.Current.Rain(Weather.RainLine(rain)); // (rain in the other city isn't news here)
                rainTold = true;
                tick.Interval = TimeSpan.FromMinutes(5); // (keeps the minutes current while it's coming)
            }
            else if (r.WetNow < 0.1) rainTold = false; // the spell is over (or never came): the next one is told again
            var more = Text("Feels " + r.Feels + "°   UV " + r.Uv + (r.Aqi >= 0 ? "   AQI " + r.Aqi + " " + Weather.AirWord(r.Aqi) : ""), 12, Theme.Secondary, FontWeights.Normal);
            more.Margin = new Thickness(0, 4, 0, 0);
            if (d == 0) Body.Children.Add(more); // (now-only lines: a forecast day shows its own below)
            if (d == 0 && r.Sunrise.Length > 0) Body.Children.Add(Text("Sunrise " + r.Sunrise + "   Sunset " + r.Sunset, 12, Theme.Secondary, FontWeights.Normal));
            var days = new UniformGrid { Columns = 4, Margin = new Thickness(0, 12, 0, 0) };
            for (int i = 1; i < Math.Min(5, r.High.Length); i++)
            {
                var col = new StackPanel();
                var dn = Text(day0.AddDays(i).ToString("ddd", CultureInfo.CurrentCulture), 11.5, Theme.Secondary, FontWeights.SemiBold);
                var ds = Text(Weather.Symbol(r.Codes[i]), 16, Theme.Primary, FontWeights.Normal);
                ds.FontFamily = new FontFamily("Segoe UI Symbol");
                var dt = Text(r.High[i] + "° " + r.Low[i] + "°", 11.5, Theme.Primary, FontWeights.Normal);
                foreach (TextBlock tb in new[] { dn, ds, dt }) { tb.HorizontalAlignment = HorizontalAlignment.Center; col.Children.Add(tb); }
                var cell = new Border { Child = col, CornerRadius = new CornerRadius(8), Padding = new Thickness(0, 3, 0, 4), Background = i == d ? Theme.Fill : Brushes.Transparent };
                int day = i;
                cell.MouseLeftButtonDown += (s, e) => { e.Handled = true; openDay = openDay == day ? -1 : day; Show(city, r); };
                days.Children.Add(cell);
            }
            Body.Children.Add(days);
            if (d > 0) Body.Children.Add(DayDetails(r, d));
        }

        // A day's details under the forecast (its name, weather and H/L are up top): rain chance, wind, sun, and the temperature through the day
        FrameworkElement DayDetails(Weather.Report r, int i)
        {
            var box = new StackPanel { Margin = new Thickness(0, 10, 0, 0) };
            string line = "";
            if (r.RainChance != null && i < r.RainChance.Length) line += "Rain " + r.RainChance[i] + "%   ";
            if (r.Wind != null && i < r.Wind.Length) line += "Wind " + r.Wind[i] + " km/h";
            if (line.Length > 0) box.Children.Add(Text(line.Trim(), 12, Theme.Secondary, FontWeights.Normal));
            if (r.Rises != null && i < r.Rises.Length && r.Rises[i].Length > 0) box.Children.Add(Text("Sunrise " + r.Rises[i] + "   Sunset " + r.Sets[i], 12, Theme.Secondary, FontWeights.Normal));
            if (r.Hours == null || r.Hours.Length == 0) return box;
            var hours = new UniformGrid { Columns = 6, Margin = new Thickness(0, 8, 0, 0) };
            DateTime day = r.Hours[0].Date.AddDays(i);
            foreach (int h in new[] { 6, 9, 12, 15, 18, 21 })
            {
                int k = Array.IndexOf(r.Hours, day.AddHours(h));
                if (k < 0 || k >= r.HourTemps.Length) continue;
                var col = new StackPanel();
                var hn = Text(day.AddHours(h).ToString("HH", CultureInfo.CurrentCulture), 11, Theme.Secondary, FontWeights.Normal);
                var hs = Text(Weather.Symbol(r.HourCodes[k]), 14, Theme.Primary, FontWeights.Normal);
                hs.FontFamily = new FontFamily("Segoe UI Symbol");
                var ht = Text(r.HourTemps[k] + "\u00B0", 11.5, Theme.Primary, FontWeights.Normal);
                foreach (TextBlock tb in new[] { hn, hs, ht }) { tb.HorizontalAlignment = HorizontalAlignment.Center; col.Children.Add(tb); }
                hours.Children.Add(col);
            }
            box.Children.Add(hours);
            return box;
        }
    }

    // The weather as a small moving drawing: sun rays turning, clouds drifting, rain or snow falling, lightning.
    // Each frame redraws the whole see-through widget, so: 10 fps, and only while it can be seen (not with the screen
    // off, a fullscreen app in front, or a window over the widget)
    public class WeatherIcon : FrameworkElement
    {
        public int Code;
        readonly DispatcherTimer frames = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
        readonly DateTime born = DateTime.UtcNow;
        bool running;
        int n;
        static readonly Brush Sun = WidgetWindow.Freeze(new SolidColorBrush(Color.FromRgb(255, 204, 0))), Blue = WidgetWindow.Freeze(new SolidColorBrush(Color.FromRgb(100, 190, 255)));
        static readonly Pen Ray = WidgetWindow.Freeze(new Pen(Sun, 2) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round }), Rain = WidgetWindow.Freeze(new Pen(Blue, 1.6) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round });
        static readonly Geometry Puff = WidgetWindow.Freeze(Shape()), Bolt = WidgetWindow.Freeze(Geometry.Parse("M24,23 L19,32 L23,32 L20,40 L28,29 L24,29 L27,23 Z"));

        // A cloud about 30 x 18 around (0, 0), flat at the bottom
        static Geometry Shape()
        {
            var g = new GeometryGroup { FillRule = FillRule.Nonzero };
            g.Children.Add(new EllipseGeometry(new Point(-6, 2), 7, 7));
            g.Children.Add(new EllipseGeometry(new Point(3, -2), 9, 9));
            g.Children.Add(new EllipseGeometry(new Point(10, 3), 6, 6));
            g.Children.Add(new RectangleGeometry(new Rect(-13, 1, 29, 8), 4, 4));
            return g;
        }

        public WeatherIcon()
        {
            Width = 46; Height = 40;
            frames.Tick += (s, e) => Tick();
            IsVisibleChanged += (s, e) => { if (IsVisible) { running = false; frames.Start(); } };
        }

        void Tick()
        {
            if (!IsVisible) { frames.Stop(); return; } // (hidden or replaced: starts again when shown)
            // Checked every 3 s, not every frame (looking for covering windows walks them all)
            if (!running || ++n % 30 == 0)
            {
                var w = Window.GetWindow(this) as GlassWindow;
                RECT r;
                running = Spectrum.ScreenIsOn && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront() && w != null && Native.GetWindowRect(w.Handle, out r) && (Widgets.OnTop || !Dock.Covered(r));
                frames.Interval = TimeSpan.FromMilliseconds(running ? 100 : 3000);
            }
            if (running) InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            double t = (DateTime.UtcNow - born).TotalSeconds;
            int c = Code;
            bool snow = c >= 71 && c <= 77 || c == 85 || c == 86, storm = c >= 95, wet = c >= 51 && !snow;
            if (c == 0) { DrawSun(dc, new Point(23, 20), 8.5, t); return; }
            if (c <= 2) { DrawSun(dc, new Point(29, 14), 6.5, t); Cloud(dc, 17 + 2.5 * Math.Sin(t * 0.6), 24, 0.85, Theme.Primary); return; }
            if (!wet && !snow) // cloudy, fog
            {
                Cloud(dc, 27 + 3 * Math.Sin(t * 0.4), 15, 0.75, Theme.Secondary);
                Cloud(dc, 19 + 3 * Math.Sin(t * 0.55 + 2), 24, 0.95, Theme.Primary);
                return;
            }
            for (int i = 0; i < 4; i++)
            {
                double x = 14 + i * 6, p = (t / (snow ? 2.4 : 0.9) + i * 0.27) % 1, y = 22 + p * 15;
                dc.PushOpacity(1 - p);
                if (snow) dc.DrawEllipse(Theme.Primary, null, new Point(x + 1.5 * Math.Sin(t * 2 + i), y), 1.7, 1.7);
                else dc.DrawLine(Rain, new Point(x, y), new Point(x - 1, y + 4));
                dc.Pop();
            }
            if (storm && t % 3.2 < 0.25) dc.DrawGeometry(Sun, null, Bolt); // a flash every few seconds
            Cloud(dc, 23 + 1.5 * Math.Sin(t * 0.5), 14, 0.95, Theme.Primary);
        }

        static void DrawSun(DrawingContext dc, Point at, double r, double t)
        {
            dc.DrawEllipse(Sun, null, at, r, r);
            double turn = t * 0.25; // radians a second: slow
            for (int i = 0; i < 8; i++)
            {
                double a = turn + i * Math.PI / 4, cos = Math.Cos(a), sin = Math.Sin(a);
                dc.DrawLine(Ray, new Point(at.X + cos * (r + 3), at.Y + sin * (r + 3)), new Point(at.X + cos * (r + 6), at.Y + sin * (r + 6)));
            }
        }

        static void Cloud(DrawingContext dc, double x, double y, double scale, Brush fill)
        {
            dc.PushTransform(new MatrixTransform(scale, 0, 0, scale, x, y));
            dc.DrawGeometry(fill, null, Puff);
            dc.Pop();
        }
    }

    public static class Weather
    {
        public class Report
        {
            public int Temp, Code, Feels, Uv, Aqi = -1; public int[] High, Low, Codes; public string Sunrise, Sunset;
            public TimeSpan Offset; public double WetNow; public DateTime[] Slots; public double[] Rain; // the city's UTC offset; rain now and in 15-minute slots (mm)
            public int[] RainChance, Wind; public string[] Rises, Sets; // per day (% / km/h); null if the service left them out
            public DateTime[] Hours; public int[] HourTemps, HourCodes;  // hourly, the city's clock, from today 00:00
        }

        // The last report (the widget's or the menu bar's), so the other one doesn't ask again
        public static Report Last;
        public static DateTime LastAt;
        public static void Keep(Report r) { Last = r; LastAt = DateTime.UtcNow; }

        // US AQI bands, in words
        public static string AirWord(int aqi) { return aqi <= 50 ? "Good" : aqi <= 100 ? "Moderate" : aqi <= 150 ? "Unhealthy for some" : aqi <= 200 ? "Unhealthy" : aqi <= 300 ? "Very unhealthy" : "Hazardous"; }

        static Dictionary<string, object> Get(string url)
        {
            string json = Http.Get(url, 10000, "Glass-desktop-widget");
            return new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
        }

        static string Num(double d) { return d.ToString("0.####", CultureInfo.InvariantCulture); }

        public static Report Fetch(double lat, double lon)
        {
            try
            {
                var d = Get("https://api.open-meteo.com/v1/forecast?latitude=" + Num(lat) + "&longitude=" + Num(lon) +
                    "&current=temperature_2m,weather_code,apparent_temperature,uv_index,precipitation&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max,wind_speed_10m_max" +
                    "&hourly=temperature_2m,weather_code&minutely_15=precipitation&forecast_minutely_15=8&timezone=auto&forecast_days=5");
                var cur = (Dictionary<string, object>)d["current"];
                var daily = (Dictionary<string, object>)d["daily"];
                Func<string, int[]> arr = k => ((System.Collections.ArrayList)daily[k]).Cast<object>().Select(o => (int)Math.Round(Convert.ToDouble(o, CultureInfo.InvariantCulture))).ToArray();
                Func<object, int> num = o => (int)Math.Round(Convert.ToDouble(o, CultureInfo.InvariantCulture));
                Func<string, string[]> clocks = k => ((System.Collections.ArrayList)daily[k]).Cast<object>().Select(o => { string iso = o as string; return iso != null && iso.Length >= 16 ? iso.Substring(11, 5) : ""; }).ToArray();
                string[] rises = clocks("sunrise"), sets = clocks("sunset");
                var r = new Report
                {
                    Temp = num(cur["temperature_2m"]), Code = Convert.ToInt32(cur["weather_code"], CultureInfo.InvariantCulture),
                    Feels = num(cur["apparent_temperature"]), Uv = num(cur["uv_index"]), Sunrise = rises.Length > 0 ? rises[0] : "", Sunset = sets.Length > 0 ? sets[0] : "",
                    High = arr("temperature_2m_max"), Low = arr("temperature_2m_min"), Codes = arr("weather_code"), Rises = rises, Sets = sets
                };
                // Rain in the next two hours (15-minute slots, the city's clock); the card still shows without it
                try
                {
                    r.Offset = TimeSpan.FromSeconds(Convert.ToDouble(d["utc_offset_seconds"], CultureInfo.InvariantCulture));
                    r.WetNow = Convert.ToDouble(cur["precipitation"] ?? 0, CultureInfo.InvariantCulture);
                    var m = (Dictionary<string, object>)d["minutely_15"];
                    r.Slots = ((System.Collections.ArrayList)m["time"]).Cast<object>().Select(o => DateTime.ParseExact((string)o, "yyyy-MM-dd'T'HH:mm", CultureInfo.InvariantCulture)).ToArray();
                    r.Rain = ((System.Collections.ArrayList)m["precipitation"]).Cast<object>().Select(o => Convert.ToDouble(o ?? 0, CultureInfo.InvariantCulture)).ToArray();
                }
                catch (Exception e) { Log.Write("weather rain: " + e.Message); r.Slots = null; }
                // A day's details (clicking a day in the widget); the card still shows without them
                try
                {
                    r.RainChance = arr("precipitation_probability_max"); r.Wind = arr("wind_speed_10m_max");
                    var h = (Dictionary<string, object>)d["hourly"];
                    Func<string, int[]> hours = k => ((System.Collections.ArrayList)h[k]).Cast<object>().Select(o => (int)Math.Round(Convert.ToDouble(o ?? 0, CultureInfo.InvariantCulture))).ToArray();
                    r.Hours = ((System.Collections.ArrayList)h["time"]).Cast<object>().Select(o => DateTime.ParseExact((string)o, "yyyy-MM-dd'T'HH:mm", CultureInfo.InvariantCulture)).ToArray();
                    r.HourTemps = hours("temperature_2m"); r.HourCodes = hours("weather_code");
                }
                catch (Exception e) { Log.Write("weather days: " + e.Message); r.Hours = null; r.RainChance = null; }
                // Air quality comes from Open-Meteo's sister service; the card still shows without it
                try { r.Aqi = num(((Dictionary<string, object>)Get("https://air-quality-api.open-meteo.com/v1/air-quality?latitude=" + Num(lat) + "&longitude=" + Num(lon) + "&current=us_aqi")["current"])["us_aqi"]); }
                catch { } // (often down for a while; the card just leaves it out, no need to fill the error log)
                return r;
            }
            catch (System.Net.WebException) { return null; } // offline or the service is busy: tries again in 2 minutes
            catch (Exception e) { Log.Write("weather: " + e.Message); return null; }
        }

        // Looks up a city name; returns (name, lat, lon) or null
        public static Tuple<string, double, double> Geocode(string city)
        {
            try
            {
                var d = Get("https://geocoding-api.open-meteo.com/v1/search?count=1&language=en&name=" + Uri.EscapeDataString(city));
                if (!d.ContainsKey("results")) return null;
                var r = (Dictionary<string, object>)((System.Collections.ArrayList)d["results"])[0];
                return Tuple.Create((string)r["name"], Convert.ToDouble(r["latitude"], CultureInfo.InvariantCulture), Convert.ToDouble(r["longitude"], CultureInfo.InvariantCulture));
            }
            catch (Exception e) { Log.Write("geocode: " + e.Message); return null; }
        }

        public static void AskCity() { AskCity(0); }
        public static void AskCity(int slot) // 0: the city; 1: the second one (the widget switches between them)
        {
            var w = new CityPrompt(slot);
            w.Show();
            Native.SetForegroundWindow(w.Handle);
            w.Activate();
        }

        public static string Symbol(int code)
        {
            if (code == 0) return "☀";                    // ☀
            if (code <= 2) return "⛅";                    // ⛅
            if (code == 3 || code == 45 || code == 48) return "☁"; // ☁
            if (code >= 71 && code <= 77 || code == 85 || code == 86) return "❄"; // ❄
            if (code >= 95) return "⚡";                   // ⚡
            return "☂";                                   // ☂ rain / drizzle / showers
        }

        // Minutes until rain starts within the hour, or -1 (none coming, or it's raining already). Open-Meteo's
        // 15-minute slot at time T holds the rain of the 15 minutes before T. 0.1 mm is the least that counts as rain
        public static int RainIn(double nowMm, DateTime now, DateTime[] slots, double[] mm)
        {
            if (nowMm >= 0.1 || slots == null || mm == null) return -1;
            for (int i = 0; i < Math.Min(slots.Length, mm.Length); i++)
            {
                DateTime from = slots[i].AddMinutes(-15);
                if (slots[i] <= now) continue; // over already
                if (from > now.AddMinutes(60)) break;
                if (mm[i] >= 0.1) return Math.Max(0, (int)Math.Round((from - now).TotalMinutes));
            }
            return -1;
        }

        public static string RainLine(int min) { return min < 5 ? "Rain starting in a few minutes" : "Rain starting in ~" + (min + 2) / 5 * 5 + " min"; }

        // The glass's sky: deep navy at night, blue by day, warm orange and pink within an hour of sunrise or sunset
        // The weather widget's tint: the sky at that hour, or (Settings > General "Icon Colours" > Weather widget) the weather:
        // warm for sun by day, grey for cloud, blue for rain, icy for snow, violet for storms
        public static Color[] Card(int code, TimeSpan now, TimeSpan rise, TimeSpan set)
        {
            bool day = now > rise && now < set;
            if (!IconColors.On("weather_card") || (code <= 2 && !day)) return Sky(now, rise, set); // (a clear night: the night sky)
            if (code <= 2) return new[] { Color.FromRgb(255, 170, 50), Color.FromRgb(255, 120, 70) };
            if (code == 3 || code == 45 || code == 48) return new[] { Color.FromRgb(110, 122, 145), Color.FromRgb(80, 90, 112) };
            if (code >= 71 && code <= 77 || code == 85 || code == 86) return new[] { Color.FromRgb(170, 205, 240), Color.FromRgb(120, 160, 220) };
            if (code >= 95) return new[] { Color.FromRgb(90, 60, 170), Color.FromRgb(40, 40, 100) };
            return new[] { Color.FromRgb(40, 100, 210), Color.FromRgb(70, 150, 235) };
        }

        public static Color[] Sky(TimeSpan now, TimeSpan rise, TimeSpan set)
        {
            bool day = now > rise && now < set;
            Color a = day ? Color.FromRgb(40, 130, 255) : Color.FromRgb(20, 34, 90), b = day ? Color.FromRgb(110, 190, 255) : Color.FromRgb(46, 28, 96);
            double glow = Math.Max(0, 1 - Math.Min(Math.Abs((now - rise).TotalMinutes), Math.Abs((now - set).TotalMinutes)) / 60);
            return new[] { ArtColors.Blend(a, Color.FromRgb(255, 140, 60), glow), ArtColors.Blend(b, Color.FromRgb(255, 80, 140), glow) };
        }

        // --shot self-check: rain due in 23 min is told (as ~25), not when it's raining already, past the hour, under 0.1 mm
        // or only in a slot that's over; the slot holding now counts as "a few minutes"; noon is blue, dusk warm, night dark
        public static string Check()
        {
            var t0 = new DateTime(2026, 12, 4, 10, 0, 0);
            DateTime[] slots = Enumerable.Range(0, 8).Select(i => t0.AddMinutes(15 * i)).ToArray(); // 10:00 .. 11:45
            DateTime now = t0.AddMinutes(7);
            Func<double, double[], int> at = (wet, mm) => RainIn(wet, now, slots, mm);
            int[] got =
            {
                at(0, new[] { 0, 0, 0, 0.4, 0, 0, 0, 0 }),   // 10:30-10:45: in 23 min
                at(0.5, new[] { 0, 0, 0, 0.4, 0, 0, 0, 0 }), // raining now
                at(0, new[] { 0, 0, 0, 0, 0, 0, 0.3, 0 }),   // 11:15: past the hour
                at(0, new[] { 0.05, 0, 0.09, 0, 0, 0, 0, 0 }), // a trace
                at(0, new[] { 0.3, 0, 0, 0, 0, 0, 0, 0 }),   // 9:45-10:00, over
                at(0, new[] { 0, 0.2, 0, 0, 0, 0, 0, 0 }),   // 10:00-10:15, now
            };
            int[] want = { 23, -1, -1, -1, -1, 0 };
            TimeSpan rise = new TimeSpan(6, 30, 0), set = new TimeSpan(17, 40, 0);
            Color noon = Sky(new TimeSpan(12, 0, 0), rise, set)[0], dusk = Sky(new TimeSpan(17, 50, 0), rise, set)[0], night = Sky(new TimeSpan(23, 0, 0), rise, set)[0];
            bool ok = got.SequenceEqual(want) && RainLine(23) == "Rain starting in ~25 min" && RainLine(0) == "Rain starting in a few minutes" &&
                noon.B > noon.R && dusk.R > dusk.B && night.R + night.G + night.B < 200;
            return (ok ? "PASS" : "FAIL [" + string.Join(",", got) + "]") + " weather rain alert and sky check";
        }

        public static string Describe(int code)
        {
            if (code == 0) return "Clear";
            if (code <= 2) return "Partly cloudy";
            if (code == 3) return "Cloudy";
            if (code == 45 || code == 48) return "Fog";
            if (code >= 51 && code <= 57) return "Drizzle";
            if (code >= 61 && code <= 67) return "Rain";
            if (code >= 71 && code <= 77) return "Snow";
            if (code >= 80 && code <= 82) return "Showers";
            if (code == 85 || code == 86) return "Snow showers";
            if (code >= 95) return "Thunderstorm";
            return "";
        }

        class CityPrompt : GlassWindow
        {
            readonly TextBox box = new TextBox();
            readonly TextBlock status;

            readonly string sfx;
            public CityPrompt(int slot)
            {
                sfx = slot == 0 ? "" : "2";
                Topmost = true;
                GlassWidth = 360;
                SizeToContent = SizeToContent.Height;
                Milk = -0.12;
                Soften = 8;
                WindowStartupLocation = WindowStartupLocation.CenterScreen;
                var col = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
                col.Children.Add(new TextBlock { Text = sfx == "" ? "Weather city" : "Second weather city", FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, Margin = new Thickness(0, 0, 0, 10) });
                box.FontFamily = Theme.Text; box.FontSize = 15; box.Foreground = Theme.Primary; box.CaretBrush = Theme.Primary;
                box.Background = Theme.Fill; box.BorderBrush = Theme.Faint; box.Padding = new Thickness(8, 5, 8, 6);
                box.Text = Settings.Get("weather_city" + sfx, "");
                col.Children.Add(box);
                status = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 8, 0, 0), Text = "Type a city, then press Enter. Esc cancels." };
                col.Children.Add(status);
                Root.Children.Add(col);
                Loaded += (s, e) => { Keyboard.Focus(box); box.SelectAll(); SpringIn(0.95); };
                PreviewKeyDown += (s, e) =>
                {
                    if (e.Key == Key.Escape) Close();
                    if (e.Key != Key.Enter) return;
                    string q = box.Text.Trim();
                    if (q.Length == 0) return;
                    status.Text = "Looking it up…";
                    ThreadPool.QueueUserWorkItem(_ =>
                    {
                        var hit = Geocode(q);
                        Dispatcher.BeginInvoke(new Action(() =>
                        {
                            if (hit == null) { status.Text = "Couldn't find that city. Try another spelling."; return; }
                            Settings.Set("weather_city" + sfx, hit.Item1);
                            Settings.Set("weather_lat" + sfx, hit.Item2);
                            Settings.Set("weather_lon" + sfx, hit.Item3);
                            if (WeatherWidget.Current != null) WeatherWidget.Current.ShowCity(sfx == "" ? 0 : 1); // (shows the city just set)
                            Close();
                        }));
                    });
                };
            }
        }
    }
}
