// Mission Control (Ctrl+Up or the dock button): every open window glides from where it is into a grid of live
// pictures (DWM thumbnails, drawn by Windows) over the blurred desktop. Click one to jump to it; click empty space,
// press Esc or Ctrl+Up again to go back. Minimized windows are left out, like macOS.
// Hover a window: its app icon, title and a close button (macOS's red X) show under it; middle-click closes it too.
// Keys: arrows / Tab move a ring between windows, Enter or Space jumps to it, Delete closes it. A closed window's
// picture leaves and the rest glide into the new grid.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public class MissionControl : GlassWindow
    {
        static MissionControl current;
        static System.Diagnostics.Stopwatch opening;
        static bool logged;
        readonly Canvas canvas = new Canvas();
        readonly List<Shot> shots = new List<Shot>();
        double dur = OpenMs, dpi = 1;
        IEasingFunction ease; // the picked glide (Emphasized in / out); null = Classic ease-out cubic
        bool closing;
        IntPtr pick;
        Shot selected;
        const double OpenMs = 280, CloseMs = 220, RelayoutMs = 200;

        class Shot
        {
            public AppWindow Win;
            public IntPtr Thumb;
            public Rect From, To;       // physical pixels (this window covers the screen from 0,0)
            public Rect Start, Goal, Now; // the glide in progress
            public RECT Last;           // what the thumbnail was last told
            public bool Inited, Closing; // Closing: WM_CLOSE already sent (a second Delete / X click must not send another)
            public Grid Frame;          // hover area: the picture's ring and, under it, the label row
            public Border Ring;         // white ring around the picture (the picture itself is drawn by Windows, on top)
            public FrameworkElement Label; // app icon, title and close button (shown on hover or selection)
            public TextBlock Title;
        }

        public static void Toggle()
        {
            if (current != null) { current.Leave(IntPtr.Zero); return; }
            opening = System.Diagnostics.Stopwatch.StartNew();
            GpuMemory.Used = true; // (its GPU pool stays until Glass restarts: see GpuMemory)
            current = new MissionControl();
            // the screen is read before the window shows, so the picture is clean (not our own black window) and Loaded needn't read again
            new System.Windows.Interop.WindowInteropHelper(current).EnsureHandle();
            current.Refresh();
            current.Show();
            Native.TakeForeground(current.Handle); // Alt tap: lets Glass take the foreground (for Esc)
            current.Activate();
        }

        MissionControl()
        {
            Topmost = true;
            RoundCorners = false;
            FlatGlass = true; // (a plain tint over the blurred screen, drawn by the GPU; a new window per opening, Closed on leave so its graphics memory is let go)
            AllowsTransparency = false; // full screen: a see-through window this big would be copied by the CPU every frame
            Milk = -0.25;
            Soften = 14;
            Root.VerticalAlignment = VerticalAlignment.Stretch;
            Sheet.BorderThickness = new Thickness(0);
            Sheet.CornerRadius = new CornerRadius(0);
            Sheet.Background = Brushes.Transparent; // clicks on empty space land here
            Left = 0; Top = 0;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;
            Root.Children.Add(canvas);
            Sheet.MouseLeftButtonUp += (s, e) => Leave(IntPtr.Zero);
            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => Leave(IntPtr.Zero);
            ContentRendered += (s, e) => Begin();
            Closed += (s, e) =>
            {
                CompositionTarget.Rendering -= Frame;
                foreach (Shot x in shots) if (x.Thumb != IntPtr.Zero) Native.DwmUnregisterThumbnail(x.Thumb);
                if (current == this) current = null;
                if (pick != IntPtr.Zero && !Gone(pick)) Glass.Windows.Activate(pick); // (not one that hid itself to the tray meanwhile: Activate would show it again)
                Native.TrimMemory();
            };
        }

        void Begin()
        {
            dpi = Dpi;
            List<AppWindow> wins = Glass.Windows.List().Where(w => !w.Minimized).ToList();
            foreach (AppWindow w in wins)
            {
                RECT r;
                if (Native.DwmGetWindowAttribute(w.Handle, 9, out r, System.Runtime.InteropServices.Marshal.SizeOf(typeof(RECT))) != 0 || r.Width <= 0) continue; // DWMWA_EXTENDED_FRAME_BOUNDS
                var x = new Shot { Win = w, From = new Rect(r.Left, r.Top, r.Width, r.Height) };
                x.Now = x.Start = x.From;
                if (Native.DwmRegisterThumbnail(Handle, w.Handle, out x.Thumb) != 0) continue;
                shots.Add(x);
                MakeFrame(x);
            }
            Place();
            foreach (Shot x in shots) x.Goal = x.To;
            if (shots.Count == 0) ShowEmpty();
            Pace(OpenMs, 350, Motion.EmphasizedDecelerate);
            fresh = true;
            CompositionTarget.Rendering += Frame;
            Frame(null, null);
            if (opening != null) { if (!logged) Log.Write("mission control: ready in " + opening.ElapsedMilliseconds + " ms, " + shots.Count + " windows"); logged = true; opening = null; } // (timings only, first opening of the session: no titles)
        }

        void ShowEmpty()
        {
            canvas.Children.Add(new TextBlock { Text = "No open windows", FontFamily = Theme.Display, FontSize = 22, Foreground = Theme.Secondary, Margin = new Thickness(Width / 2 - 90, Height / 2 - 20, 0, 0) });
        }

        // The WPF side of one window: a ring and a label row. The ring is around the picture (the live picture is drawn by Windows on top of this window)
        void MakeFrame(Shot x)
        {
            x.Ring = new Border { CornerRadius = new CornerRadius(6), BorderThickness = new Thickness(3), BorderBrush = Brushes.Transparent, Background = Brushes.Transparent, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            var title = x.Title = Dropdown.Text(x.Win.Title, 13, Theme.Primary, true);
            var icon = new Image { Width = 18, Height = 18, Margin = new Thickness(0, 0, 7, 0), VerticalAlignment = VerticalAlignment.Center };
            var close = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(11), Background = Theme.Fill, Margin = new Thickness(9, 0, 0, 0), Child = Dropdown.Glyph("\uE711", 10, Theme.Primary), ToolTip = "Close window" };
            close.MouseEnter += (s, e) => close.Background = Theme.FillHover2;
            close.MouseLeave += (s, e) => close.Background = Theme.Fill;
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top, Opacity = 0 };
            row.Children.Add(icon); row.Children.Add(title); row.Children.Add(close);
            x.Label = row;
            x.Frame = new Grid { Background = Brushes.Transparent };
            x.Frame.Children.Add(x.Ring); x.Frame.Children.Add(row);
            Shot me = x;
            // The app's icon comes from a background thread (the label is hidden till hovered, nobody waits for it)
            AppEntry app = Catalog.Find(x.Win.Exe, x.Win.Aumid);
            bool perApp = GlassColours.Mode == "perapp"; // Glass colour "Match each app": the tile's frame takes the app's colour, from the icon when it arrives (loading icons here held up the opening)
            IconWorker.Get(app != null ? app.Parsing : x.Win.Exe, (int)Math.Round(18 * dpi), src =>
            {
                if (src == null) { icon.Visibility = Visibility.Collapsed; return; }
                icon.Source = src;
                var bmp = src as System.Windows.Media.Imaging.BitmapSource;
                Color[] pair = perApp && bmp != null && bmp.PixelWidth > 0 ? ArtColors.From(bmp, Theme.Light) : null;
                if (pair != null) me.Ring.Background = new SolidColorBrush(Color.FromArgb(140, pair[0].R, pair[0].G, pair[0].B));
            });
            x.Frame.MouseEnter += (s, e) => Select(me);
            x.Frame.MouseLeave += (s, e) => { if (selected == me) Select(null); };
            x.Frame.MouseUp += (s, e) => { if (e.ChangedButton == MouseButton.Middle) { e.Handled = true; CloseWindow(me); } };
            x.Frame.MouseLeftButtonUp += (s, e) => e.Handled = true; // (the label row's empty space: not "empty desktop")
            x.Ring.MouseLeftButtonUp += (s, e) => { e.Handled = true; Leave(me.Win.Handle); };
            close.MouseLeftButtonUp += (s, e) => { e.Handled = true; CloseWindow(me); };
            canvas.Children.Add(x.Frame);
        }

        // The grid for the windows still there: each Shot's To, and its hover area on the canvas
        void Place()
        {
            double top = (MenuBar.BarHeight + 40) * dpi, bottom = (Dock.PillHeight + 40) * dpi, side = 50 * dpi;
            Rect area = new Rect(side, top, Width * dpi - 2 * side, Height * dpi - top - bottom);
            List<Rect> cells = Layout(shots.Select(x => x.From.Size).ToList(), area, 40 * dpi);
            for (int i = 0; i < shots.Count; i++)
            {
                Shot x = shots[i];
                x.To = cells[i];
                double w = x.To.Width / dpi, h = x.To.Height / dpi, fw = Math.Max(w + 8, 150);
                x.Ring.Width = w + 8; x.Ring.Height = h + 8;
                x.Label.Margin = new Thickness(0, h + 8 + 6, 0, 0);
                x.Title.MaxWidth = Math.Max(40, fw - 18 - 7 - 31); // (icon, gap, and the close button's room)
                x.Frame.Width = fw; x.Frame.Height = h + 8 + 38;
                Canvas.SetLeft(x.Frame, (x.To.Left + x.To.Width / 2) / dpi - fw / 2);
                Canvas.SetTop(x.Frame, x.To.Top / dpi - 4);
            }
        }

        void Select(Shot x)
        {
            if (selected != null) { selected.Ring.BorderBrush = Brushes.Transparent; selected.Label.Opacity = 0; }
            selected = x;
            if (x != null) { x.Ring.BorderBrush = Theme.Primary; x.Label.Opacity = 1; }
        }

        void OnKey(object s, KeyEventArgs e)
        {
            if (closing) return;
            e.Handled = true;
            switch (e.Key)
            {
                case Key.Escape: Leave(IntPtr.Zero); break;
                case Key.Enter: case Key.Space: if (selected != null) Leave(selected.Win.Handle); break;
                case Key.Delete: if (selected != null) CloseWindow(selected); break;
                case Key.Tab: case Key.Right: case Key.Left: case Key.Up: case Key.Down: Step(e.Key); break;
                default: e.Handled = false; break;
            }
        }

        // Arrows go to the nearest window in that direction; Tab (Shift+Tab) walks the list
        void Step(Key k)
        {
            if (shots.Count == 0) return;
            if (selected == null) { Select(shots[0]); return; }
            if (k == Key.Tab) { int i = shots.IndexOf(selected), n = shots.Count; Select(shots[(i + (Keyboard.Modifiers == ModifierKeys.Shift ? n - 1 : 1)) % n]); return; }
            Point c = Center(selected);
            Shot best = null;
            double bestScore = double.MaxValue;
            foreach (Shot x in shots)
            {
                if (x == selected) continue;
                double dx = Center(x).X - c.X, dy = Center(x).Y - c.Y;
                double along = k == Key.Right ? dx : k == Key.Left ? -dx : k == Key.Down ? dy : -dy, across = (k == Key.Right || k == Key.Left) ? dy : dx;
                if (along < 5) continue;
                double score = along + 2 * Math.Abs(across);
                if (score < bestScore) { bestScore = score; best = x; }
            }
            if (best != null) Select(best);
        }

        static Point Center(Shot x) { return new Point(x.To.Left + x.To.Width / 2, x.To.Top + x.To.Height / 2); }

        // Gone like in the window list: not visible, or cloaked
        static bool Gone(IntPtr h) { return !Native.IsWindowVisible(h) || Native.Cloaked(h); }

        // WM_CLOSE like the taskbar's: the app may ask to save first. Once the window is gone its picture leaves and the rest glide into the new grid.
        // A save prompt (it would open behind this full-screen window), or still there after 6 s: leave Mission Control to that window, which brings it forward.
        void CloseWindow(Shot x)
        {
            if (closing || x.Closing) return;
            x.Closing = true;
            Glass.Windows.Close(x.Win.Handle);
            int tries = 0;
            var wait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            wait.Tick += (s, e) =>
            {
                if (closing || !shots.Contains(x)) { wait.Stop(); return; }
                IntPtr h = x.Win.Handle;
                if (Gone(h)) { wait.Stop(); Remove(x); return; }
                IntPtr popup = Glass.Windows.GetLastActivePopup(h);
                bool prompt = popup != h && popup != IntPtr.Zero && Native.IsWindowVisible(popup); // a save box, which would open behind this full-screen window
                if (!prompt && ++tries < 24) return; // (no prompt: a slow app is given 6 s to close)
                wait.Stop();
                x.Closing = false;
                Leave(h);
            };
            wait.Start();
        }

        void Remove(Shot x)
        {
            if (x.Thumb != IntPtr.Zero) Native.DwmUnregisterThumbnail(x.Thumb);
            canvas.Children.Remove(x.Frame);
            if (selected == x) selected = null;
            shots.Remove(x);
            if (shots.Count == 0) { ShowEmpty(); return; }
            Place();
            foreach (Shot y in shots) { y.Start = y.Now; y.Goal = y.To; }
            Glide(RelayoutMs);
        }

        void Glide(double ms)
        {
            dur = ms;
            ease = null;
            fresh = true;
            CompositionTarget.Rendering -= Frame;
            CompositionTarget.Rendering += Frame;
        }

        // Rows and columns that make the pictures as big as possible; each keeps its window's shape, never upscaled
        public static List<Rect> Layout(List<Size> sizes, Rect area, double gap)
        {
            var best = new List<Rect>();
            double bestArea = -1;
            int n = sizes.Count;
            for (int cols = 1; cols <= Math.Max(1, n); cols++)
            {
                int rows = (n + cols - 1) / cols;
                double cw = (area.Width - gap * (cols - 1)) / cols, ch = (area.Height - gap * (rows - 1)) / rows;
                if (cw <= 0 || ch <= 0) continue;
                var cells = new List<Rect>();
                double total = 0;
                for (int i = 0; i < n; i++)
                {
                    int r = i / cols, c = i % cols, inRow = Math.Min(cols, n - r * cols);
                    double k = Math.Min(1, Math.Min(cw / sizes[i].Width, ch / sizes[i].Height));
                    double w = sizes[i].Width * k, h = sizes[i].Height * k;
                    double rowLeft = area.Left + (area.Width - (inRow * cw + (inRow - 1) * gap)) / 2; // a short last row is centred
                    double x = rowLeft + c * (cw + gap) + (cw - w) / 2, y = area.Top + r * (ch + gap) + (ch - h) / 2;
                    cells.Add(new Rect(x, y, w, h));
                    total += w * h;
                }
                if (total > bestArea) { bestArea = total; best = cells; }
            }
            return best;
        }

        // --shot self-check for Layout: nothing overlaps or leaves the area, shapes are kept
        public static string LayoutCheck()
        {
            var area = new Rect(0, 0, 1600, 900);
            var sizes = new List<Size> { new Size(1920, 1080), new Size(800, 600), new Size(400, 900), new Size(2880, 1800), new Size(1000, 1000) };
            List<Rect> cells = Layout(sizes, area, 20);
            bool ok = cells.Count == sizes.Count;
            for (int i = 0; ok && i < cells.Count; i++)
            {
                ok = area.Contains(cells[i]) && Math.Abs(cells[i].Width / cells[i].Height - sizes[i].Width / sizes[i].Height) < 0.01;
                for (int j = 0; ok && j < i; j++) ok = !cells[i].IntersectsWith(cells[j]) || Rect.Intersect(cells[i], cells[j]).Width * Rect.Intersect(cells[i], cells[j]).Height < 1;
            }
            return (ok ? "PASS" : "FAIL") + " Mission Control layout check: " + sizes.Count + " windows fit without overlapping";
        }

        TimeSpan began; bool fresh; // frames are timed by their own clock (DateTime moves in 15.6 ms steps: the glide juddered)
        void Frame(object s, EventArgs e)
        {
            // (called directly once before showing, with no frame: the pictures start where they are)
            var re = e as RenderingEventArgs;
            double t = 0;
            if (re != null)
            {
                if (fresh) { fresh = false; began = re.RenderingTime; }
                t = Math.Min(1, (re.RenderingTime - began).TotalMilliseconds / dur);
            }
            double p = ease != null ? ease.Ease(t) : 1 - Math.Pow(1 - t, 3); // ease out
            foreach (Shot x in shots)
            {
                x.Now = new Rect(Lerp(x.Start.Left, x.Goal.Left, p), Lerp(x.Start.Top, x.Goal.Top, p), Lerp(x.Start.Width, x.Goal.Width, p), Lerp(x.Start.Height, x.Goal.Height, p));
                var r = new RECT { Left = (int)x.Now.Left, Top = (int)x.Now.Top, Right = (int)x.Now.Right, Bottom = (int)x.Now.Bottom };
                if (x.Inited && r.Left == x.Last.Left && r.Top == x.Last.Top && r.Right == x.Last.Right && r.Bottom == x.Last.Bottom) continue; // (nothing moved: no call into Windows)
                // the first call also sets what stays: opaque, visible, the whole window (not just its client area)
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = x.Inited ? 0x1 : 0x1 | 0x4 | 0x8 | 0x10, rcDestination = r, opacity = 255, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(x.Thumb, ref props);
                x.Inited = true; x.Last = r;
            }
            if (t < 1) return;
            CompositionTarget.Rendering -= Frame;
            if (closing) Close();
        }

        // Back to the desktop: every picture glides back to its window, then this closes (and the picked window comes forward)
        void Leave(IntPtr window)
        {
            if (closing) return;
            closing = true;
            pick = window;
            foreach (Shot x in shots) { x.Frame.Visibility = Visibility.Collapsed; x.Start = x.Now; x.Goal = x.From; }
            if (shots.Count == 0 || !IsLoaded) { Close(); return; }
            Glide(CloseMs);
            Pace(CloseMs, 280, Motion.EmphasizedAccelerate);
        }

        // Settings > Animations "Mission Control": the picked glide (350 ms open, 280 ms close), Classic, or at once
        void Pace(double classic, double picked, IEasingFunction look)
        {
            bool rich = Motion.Rich("mission");
            dur = !Motion.On("mission") ? 1 : rich ? Motion.Ms("mission", picked) : classic;
            ease = rich ? look : null;
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
    }
}
