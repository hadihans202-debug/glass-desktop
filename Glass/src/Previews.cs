// Hover previews above a dock icon (beside it on a side dock), like Windows' taskbar: a glass strip with a live picture of each of the app's
// windows (drawn by Windows itself: DWM thumbnails, nothing is copied), its title and an x on hover.
// Click a picture to switch to that window. The strip is closed (not hidden) when the mouse leaves, so it can
// never be left behind catching clicks.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public class Previews : GlassWindow
    {
        const double CardWidth = 220, ThumbHeight = 132;
        const int Most = 6; // more windows: the dock's right-click menu lists them all
        static Previews current;
        public static bool IsOpen { get { return current != null; } }
        public static POINT LastCenter; // where the strip last was (--shot checks the spot is clear after it closed)

        readonly DockItem item;
        readonly Rect icon; // physical pixels
        readonly StackPanel row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(5) };
        readonly Dictionary<Border, AppWindow> boxes = new Dictionary<Border, AppWindow>();
        readonly Dictionary<Border, IntPtr> thumbs = new Dictionary<Border, IntPtr>();
        readonly DispatcherTimer watch = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };

        public static void Show(DockItem it, Rect icon)
        {
            if (current != null) { if (current.item == it) return; current.Close(); }
            current = new Previews(it, icon);
            current.Show();
        }

        public static void CloseAll() { if (current != null) current.Close(); }

        Previews(DockItem it, Rect icon)
        {
            item = it;
            if (it.App != null) ColourApp = it.App.Parsing; // (Glass colour "Match each app")
            MotionArea = "menus";
            this.icon = icon;
            Topmost = true;
            NoActivate = true;
            ShowActivated = false;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 16;
            Root.Children.Add(row);
            foreach (AppWindow w in it.Wins.Take(Most)) row.Children.Add(Card(w));
            Fit();
            ContentRendered += (s, e) => PlaceThumbs();
            Closed += (s, e) =>
            {
                watch.Stop();
                foreach (IntPtr t in thumbs.Values) Native.DwmUnregisterThumbnail(t);
                thumbs.Clear();
                if (current == this) current = null;
            };
            // Closes once the mouse is off both the strip and the column between it and the icon
            watch.Tick += (s, e) =>
            {
                POINT p; RECT r;
                Native.GetCursorPos(out p);
                if (!Native.GetWindowRect(Handle, out r)) return;
                int m = (int)(Shadow * Dpi);
                bool inStrip = p.X >= r.Left + m && p.X <= r.Right - m && p.Y >= r.Top + m && p.Y <= r.Bottom - m;
                bool inColumn = Dock.Side == 0 ? p.X >= icon.Left && p.X <= icon.Right && p.Y >= r.Bottom - m
                    : p.Y >= icon.Top && p.Y <= icon.Bottom && (Dock.Side < 0 ? p.X <= r.Left + m : p.X >= r.Right - m);
                if (!inStrip && !inColumn) Close();
            };
            if (!App.ShotMode) watch.Start();
        }

        // Exact size from the cards, centred over the icon, bottom just above it (a side dock: beside it, centred on it),
        // kept on screen
        void Fit()
        {
            row.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Size s = row.DesiredSize;
            GlassWidth = s.Width;
            Root.Height = s.Height;
            Height = s.Height + 2 * Shadow;
            double dpi = App.SystemDpi, cx = (icon.Left + icon.Width / 2) / dpi, sw = SystemParameters.PrimaryScreenWidth;
            if (Dock.Side == 0)
            {
                Left = Math.Max(6, Math.Min(sw - s.Width - 6, cx - s.Width / 2)) - Shadow;
                Top = icon.Top / dpi - 10 - s.Height - Shadow;
            }
            else
            {
                double x = Dock.Side < 0 ? icon.Right / dpi + 10 : icon.Left / dpi - 10 - s.Width, cy = (icon.Top + icon.Height / 2) / dpi;
                Left = Math.Max(6, Math.Min(sw - s.Width - 6, x)) - Shadow;
                Top = Math.Max(6, Math.Min(SystemParameters.PrimaryScreenHeight - s.Height - 6, cy - s.Height / 2)) - Shadow;
            }
            LastCenter = new POINT { X = (int)((Left + Shadow + s.Width / 2) * dpi), Y = (int)((Top + Shadow + s.Height / 2) * dpi) };
        }

        FrameworkElement Card(AppWindow w)
        {
            var close = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = Brushes.Transparent, Opacity = 0, Margin = new Thickness(4, 0, 0, 0), Child = Dropdown.Glyph("", 9, Theme.Primary) };
            var head = new DockPanel { Margin = new Thickness(3, 0, 0, 6) };
            DockPanel.SetDock(close, System.Windows.Controls.Dock.Right);
            head.Children.Add(close);
            head.Children.Add(Dropdown.Text(w.Title, 12, Theme.Primary, false));
            var box = new Border { Height = ThumbHeight, Background = Brushes.Transparent };
            // A minimized window has no picture to show: its app's icon instead
            if (Native.IsIconic(w.Handle) && item.Icon != null) box.Child = new Image { Source = item.Icon.Source, Width = 48, Height = 48 };
            boxes[box] = w;
            var stack = new StackPanel();
            stack.Children.Add(head);
            stack.Children.Add(box);
            var card = new Border { Width = CardWidth, Padding = new Thickness(6), CornerRadius = new CornerRadius(10), Background = Brushes.Transparent, Child = stack };
            card.MouseEnter += (s, e) => { card.Background = Theme.FillHover; close.Opacity = 1; };
            card.MouseLeave += (s, e) => { card.Background = Brushes.Transparent; close.Opacity = 0; };
            close.MouseEnter += (s, e) => close.Background = Theme.FillHover2;
            close.MouseLeave += (s, e) => close.Background = Brushes.Transparent;
            close.MouseLeftButtonUp += (s, e) => { e.Handled = true; Glass.Windows.Close(w.Handle); Remove(card, box); };
            card.MouseLeftButtonUp += (s, e) => { Close(); App.Dock.Open(item, w); };
            return card;
        }

        void Remove(Border card, Border box)
        {
            IntPtr t;
            if (thumbs.TryGetValue(box, out t)) { Native.DwmUnregisterThumbnail(t); thumbs.Remove(box); }
            boxes.Remove(box);
            row.Children.Remove(card);
            if (row.Children.Count == 0) { Close(); return; }
            Fit();
            Dispatcher.BeginInvoke(new Action(PlaceThumbs), DispatcherPriority.Loaded); // after the new layout
        }

        // Each live picture fills its box, keeping the window's shape
        void PlaceThumbs()
        {
            double dpi = Dpi;
            foreach (var kv in boxes)
            {
                Border box = kv.Key;
                if (box.Child != null) continue; // minimized: icon
                IntPtr t;
                if (!thumbs.TryGetValue(box, out t))
                {
                    if (Native.DwmRegisterThumbnail(Handle, kv.Value.Handle, out t) != 0) continue;
                    thumbs[box] = t;
                }
                Rect b = box.TransformToAncestor(this).TransformBounds(new Rect(box.RenderSize));
                SIZE src;
                double sw = b.Width, sh = b.Height;
                if (Native.DwmQueryThumbnailSourceSize(t, out src) == 0 && src.cx > 0 && src.cy > 0)
                {
                    double k = Math.Min(b.Width / src.cx, b.Height / src.cy);
                    sw = src.cx * k; sh = src.cy * k;
                }
                double x = b.Left + (b.Width - sw) / 2, y = b.Top + (b.Height - sh) / 2;
                var props = new DWM_THUMBNAIL_PROPERTIES
                {
                    dwFlags = 0x1 | 0x4 | 0x8 | 0x10, // destination, opacity, visible, client-area-only
                    rcDestination = new RECT { Left = (int)(x * dpi), Top = (int)(y * dpi), Right = (int)((x + sw) * dpi), Bottom = (int)((y + sh) * dpi) },
                    opacity = 255, fVisible = true, fSourceClientAreaOnly = false
                };
                Native.DwmUpdateThumbnailProperties(t, ref props);
            }
        }
    }
}
