// Downloads stack: the Downloads folder at the right of the dock. Click it for a glass grid of the 12 newest
// downloads above the icon: click one to open it, drag it out, right-click for more, "Open in Explorer" below.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;

namespace Glass
{
    public class Stack : GlassWindow
    {
        public static readonly string Folder = Native.KnownFolder(new Guid("374DE290-123F-4565-9164-39C4925E467B")) // FOLDERID_Downloads
            ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
        const double Cell = 96;
        static Stack current;
        static DateTime closedAt;
        bool closing;

        public static void CloseForShot() { if (current != null) current.Dismiss(); } // --shot

        public static void Toggle(Rect icon)
        {
            if (current != null) { current.Dismiss(); return; }
            if ((DateTime.UtcNow - closedAt).TotalMilliseconds < 300) return; // that click on the icon is what closed it
            current = new Stack(icon);
            current.Show();
            current.Activate();
        }

        // Newest first; Windows' own clutter and unfinished downloads left out
        public static List<FileSystemInfo> Newest(int n)
        {
            try
            {
                return new DirectoryInfo(Folder).EnumerateFileSystemInfos()
                    .Where(f => (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0)
                    .Where(f => !new[] { ".crdownload", ".part", ".tmp", ".partial" }.Contains(f.Extension.ToLowerInvariant()))
                    .OrderByDescending(f => f.CreationTime > f.LastWriteTime ? f.CreationTime : f.LastWriteTime).Take(n).ToList();
            }
            catch (Exception e) { Log.Write("downloads stack: " + e.GetType().Name); return new List<FileSystemInfo>(); } // (messages hold the folder's path)
        }

        Stack(Rect icon)
        {
            GpuSeeThrough = true; // (its fan-out was copied by the CPU each frame)
            Topmost = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 16;
            var col = new StackPanel { Margin = new Thickness(8) };
            col.Children.Add(Dropdown.Text("Downloads", 13.5, Theme.Primary, true));
            ((TextBlock)col.Children[0]).Margin = new Thickness(6, 2, 0, 6);
            var grid = new UniformGrid { Columns = 4 };
            List<FileSystemInfo> files = Newest(12);
            foreach (FileSystemInfo f in files) grid.Children.Add(Tile(f.FullName, f.Name));
            if (files.Count == 0) col.Children.Add(Dropdown.Text("Nothing downloaded yet", 12.5, Theme.Secondary, false));
            col.Children.Add(grid);
            var open = new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(8, 5, 8, 6), Margin = new Thickness(0, 6, 0, 0), Background = Brushes.Transparent, Child = Dropdown.Text("Open in Explorer  ›", 12.5, Theme.Primary, false) };
            open.MouseEnter += (s, e) => open.Background = Theme.FillHover;
            open.MouseLeave += (s, e) => open.Background = Brushes.Transparent;
            open.MouseLeftButtonUp += (s, e) => { Dismiss(); Catalog.Open(Folder); };
            col.Children.Add(open);
            Root.Children.Add(col);
            // Exact size from the content, centred over the icon (letting WPF size these windows left them screen-wide)
            col.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Size sz = col.DesiredSize;
            GlassWidth = sz.Width;
            Root.Height = sz.Height;
            Height = sz.Height + 2 * Shadow;
            double dpi = App.SystemDpi, cx = (icon.Left + icon.Width / 2) / dpi, sw = SystemParameters.PrimaryScreenWidth;
            if (Dock.Side == 0)
            {
                Left = Math.Max(6, Math.Min(sw - sz.Width - 6, cx - sz.Width / 2)) - Shadow;
                Top = icon.Top / dpi - 12 - sz.Height - Shadow;
            }
            else // (a side dock: beside the icon, as its window previews open)
            {
                double x = Dock.Side < 0 ? icon.Right / dpi + 12 : icon.Left / dpi - 12 - sz.Width, cy = (icon.Top + icon.Height / 2) / dpi;
                Left = Math.Max(6, Math.Min(sw - sz.Width - 6, x)) - Shadow;
                Top = Math.Max(6, Math.Min(SystemParameters.PrimaryScreenHeight - sz.Height - 6, cy - sz.Height / 2)) - Shadow;
            }
            Deactivated += (s, e) => Dismiss();
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Dismiss(); };
            Closed += (s, e) => { if (current == this) current = null; closedAt = DateTime.UtcNow; };
            MotionArea = "menus";
            Loaded += (s, e) => SpringIn(0.94);
        }

        FrameworkElement Tile(string path, string name)
        {
            var img = new Image { Width = 52, Height = 52, Source = Icons.Get(path, 104), Margin = new Thickness(0, 6, 0, 4) };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
            var label = new TextBlock { Text = name, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Primary, TextAlignment = TextAlignment.Center, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, MaxHeight = 30, Margin = new Thickness(4, 0, 4, 4) };
            var stack = new StackPanel();
            stack.Children.Add(img);
            stack.Children.Add(label);
            var tile = new Border { Width = Cell, CornerRadius = new CornerRadius(8), Background = Brushes.Transparent, Child = stack, ToolTip = name };
            tile.MouseEnter += (s, e) => tile.Background = Theme.FillHover;
            tile.MouseLeave += (s, e) => tile.Background = Brushes.Transparent;
            Point down = new Point(double.NaN, 0);
            tile.MouseLeftButtonDown += (s, e) => { down = e.GetPosition(this); };
            tile.MouseMove += (s, e) =>
            {
                if (double.IsNaN(down.X) || e.LeftButton != MouseButtonState.Pressed || (e.GetPosition(this) - down).Length < 6) return;
                down.X = double.NaN;
                // Drag out: the file goes wherever it's dropped (a folder, an app, a chat)
                DragOut.Start(new[] { path }, null); // a helper running as you does the drag (admin windows can't drag into normal apps)
            };
            tile.MouseLeftButtonUp += (s, e) => { if (double.IsNaN(down.X)) return; down.X = double.NaN; Dismiss(); Catalog.Open(path); };
            tile.MouseRightButtonUp += (s, e) =>
            {
                POINT p;
                Native.GetCursorPos(out p);
                var rows = new List<GlassMenu.Row>
                {
                    new GlassMenu.Row("Open", () => { Dismiss(); Catalog.Open(path); }),
                    new GlassMenu.Row("Show in Folder", () => { Dismiss(); Search.Reveal(new Hit { File = path }); }),
                    new GlassMenu.Row("Copy", () => { var list = new System.Collections.Specialized.StringCollection(); list.Add(path); Clipboard.SetFileDropList(list); }),
                };
                GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi), false, true);
                e.Handled = true;
            };
            return tile;
        }

        void Dismiss()
        {
            if (closing) return;
            closing = true;
            SpringOut(0.96, Close);
        }
    }
}
