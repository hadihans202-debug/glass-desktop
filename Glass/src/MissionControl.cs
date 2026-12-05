// Mission Control (Ctrl+Up or the dock button): every open window glides from where it is into a grid of live
// pictures (DWM thumbnails, drawn by Windows) over the blurred desktop. Click one to jump to it; click empty space,
// press Esc or Ctrl+Up again to go back. Minimized windows are left out, like macOS.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Glass
{
    public class MissionControl : GlassWindow
    {
        static MissionControl current;
        readonly Canvas canvas = new Canvas();
        readonly List<Shot> shots = new List<Shot>();
        DateTime start;
        bool closing;
        IntPtr pick;
        const double OpenMs = 280, CloseMs = 220;

        class Shot
        {
            public AppWindow Win;
            public IntPtr Thumb;
            public Rect From, To; // physical pixels (this window covers the screen from 0,0)
            public Border Frame;
            public TextBlock Title;
        }

        public static void Toggle()
        {
            if (current != null) { current.Leave(IntPtr.Zero); return; }
            current = new MissionControl();
            current.Show();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero); // Alt tap: lets Glass take the foreground (for Esc)
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(current.Handle);
            current.Activate();
        }

        MissionControl()
        {
            Topmost = true;
            RoundCorners = false;
            SoftwareDraw = true; // (seldom open: its GPU surfaces stayed in the driver's pool = RAM on the integrated GPU)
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
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { Leave(IntPtr.Zero); e.Handled = true; } };
            Deactivated += (s, e) => Leave(IntPtr.Zero);
            ContentRendered += (s, e) => Begin();
            Closed += (s, e) =>
            {
                CompositionTarget.Rendering -= Frame;
                foreach (Shot x in shots) if (x.Thumb != IntPtr.Zero) Native.DwmUnregisterThumbnail(x.Thumb);
                if (current == this) current = null;
                if (pick != IntPtr.Zero) Glass.Windows.Activate(pick);
                Native.TrimMemory();
            };
        }

        void Begin()
        {
            double dpi = Dpi;
            List<AppWindow> wins = Glass.Windows.List().Where(w => !w.Minimized).ToList();
            foreach (AppWindow w in wins)
            {
                RECT r;
                if (Native.DwmGetWindowAttribute(w.Handle, 9, out r, System.Runtime.InteropServices.Marshal.SizeOf(typeof(RECT))) != 0 || r.Width <= 0) continue; // DWMWA_EXTENDED_FRAME_BOUNDS
                var x = new Shot { Win = w, From = new Rect(r.Left, r.Top, r.Width, r.Height) };
                if (Native.DwmRegisterThumbnail(Handle, w.Handle, out x.Thumb) != 0) continue;
                shots.Add(x);
            }
            // Grid area: under the menu bar, above the dock, with room for titles
            double top = (MenuBar.BarHeight + 40) * dpi, bottom = (Dock.PillHeight + 40) * dpi, side = 50 * dpi;
            Rect area = new Rect(side, top, Width * dpi - 2 * side, Height * dpi - top - bottom);
            List<Rect> cells = Layout(shots.Select(x => x.From.Size).ToList(), area, 28 * dpi);
            for (int i = 0; i < shots.Count; i++)
            {
                Shot x = shots[i];
                x.To = cells[i];
                // The white frame and the title (shown on hover) are WPF; the live picture is drawn by Windows on top
                x.Frame = new Border { Width = x.To.Width / dpi + 8, Height = x.To.Height / dpi + 8, CornerRadius = new CornerRadius(6), BorderThickness = new Thickness(3), BorderBrush = Brushes.Transparent, Background = Brushes.Transparent };
                Canvas.SetLeft(x.Frame, x.To.Left / dpi - 4);
                Canvas.SetTop(x.Frame, x.To.Top / dpi - 4);
                x.Title = Dropdown.Text(x.Win.Title, 13, Theme.Primary, true);
                x.Title.MaxWidth = Math.Max(120, x.To.Width / dpi);
                x.Title.Opacity = 0;
                x.Title.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
                Canvas.SetLeft(x.Title, (x.To.Left + x.To.Width / 2) / dpi - Math.Min(x.Title.DesiredSize.Width, x.Title.MaxWidth) / 2);
                Canvas.SetTop(x.Title, x.To.Bottom / dpi + 8);
                Shot me = x;
                x.Frame.MouseEnter += (s, e) => { me.Frame.BorderBrush = Theme.Primary; me.Title.Opacity = 1; };
                x.Frame.MouseLeave += (s, e) => { me.Frame.BorderBrush = Brushes.Transparent; me.Title.Opacity = 0; };
                x.Frame.MouseLeftButtonUp += (s, e) => { e.Handled = true; Leave(me.Win.Handle); };
                canvas.Children.Add(x.Frame);
                canvas.Children.Add(x.Title);
            }
            if (shots.Count == 0) canvas.Children.Add(new TextBlock { Text = "No open windows", FontFamily = Theme.Display, FontSize = 22, Foreground = Theme.Secondary, Margin = new Thickness(Width / 2 - 90, Height / 2 - 20, 0, 0) });
            start = DateTime.UtcNow;
            CompositionTarget.Rendering += Frame;
            Frame(null, null);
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

        void Frame(object s, EventArgs e)
        {
            double t = Math.Min(1, (DateTime.UtcNow - start).TotalMilliseconds / (closing ? CloseMs : OpenMs));
            double p = 1 - Math.Pow(1 - t, 3); // ease out
            foreach (Shot x in shots)
            {
                Rect a = closing ? x.To : x.From, b = closing ? x.From : x.To;
                var r = new RECT { Left = (int)Lerp(a.Left, b.Left, p), Top = (int)Lerp(a.Top, b.Top, p), Right = (int)Lerp(a.Right, b.Right, p), Bottom = (int)Lerp(a.Bottom, b.Bottom, p) };
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = 0x1 | 0x4 | 0x8 | 0x10, rcDestination = r, opacity = 255, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(x.Thumb, ref props);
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
            foreach (Shot x in shots) { x.Frame.Visibility = Visibility.Collapsed; x.Title.Visibility = Visibility.Collapsed; }
            if (shots.Count == 0 || !IsLoaded) { Close(); return; }
            start = DateTime.UtcNow;
            CompositionTarget.Rendering -= Frame;
            CompositionTarget.Rendering += Frame;
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
    }
}
