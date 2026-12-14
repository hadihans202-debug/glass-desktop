// Downloads stack: the Downloads folder at the right of the dock. Click it for a glass panel above the icon (v2):
// "Downloads" with sort chips (Date / Kind / Name), TODAY as big previews (Windows' own thumbnails for pictures, videos and
// PDFs, read off the UI thread; a ring on a file still downloading) and EARLIER as compact rows, "Open folder" at the
// bottom. Click selects, double-click or Enter opens, Space shows it large (Quick Look), drag one out to any app,
// right-click for more. A new sort glides the files to their new places (FLIP).
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using Path = System.IO.Path;

namespace Glass
{
    public class Stack : GlassWindow
    {
        public static readonly string Folder = Native.KnownFolder(new Guid("374DE290-123F-4565-9164-39C4925E467B")) // FOLDERID_Downloads
            ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
        const double Cell = 104, PicW = 92, PicH = 70;
        const int MaxToday = 8, MaxEarlier = 6;
        static Stack current;
        static DateTime closedAt;
        bool closing;
        readonly Rect icon;
        readonly StackPanel content = new StackPanel(); // the sections (rebuilt for a new sort)
        readonly StackPanel chips = new StackPanel { Orientation = Orientation.Horizontal };
        readonly Dictionary<string, Border> items = new Dictionary<string, Border>(StringComparer.OrdinalIgnoreCase); // path -> its tile or row
        readonly Dictionary<string, Action<double>> rings = new Dictionary<string, Action<double>>(); // a download's key -> its ring
        readonly List<string> order = new List<string>(); // the files as shown (arrow keys)
        string selected;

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
                    .OrderByDescending(When).Take(n).ToList();
            }
            catch (Exception e) { Log.Write("downloads stack: " + e.GetType().Name); return new List<FileSystemInfo>(); } // (messages hold the folder's path)
        }

        static DateTime When(FileSystemInfo f) { return f.CreationTime > f.LastWriteTime ? f.CreationTime : f.LastWriteTime; }

        static string Sort { get { return Settings.Get("stack_sort", "date"); } }

        Stack(Rect at)
        {
            icon = at;
            GpuSeeThrough = true; // (its fan-out was copied by the CPU each frame)
            Topmost = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 16;
            var col = new StackPanel { Margin = new Thickness(10, 10, 10, 8), Width = 4 * Cell + 4 };
            // Header: "Downloads" and the sort chips
            var head = new DockPanel { Margin = new Thickness(4, 0, 0, 8) };
            DockPanel.SetDock(chips, System.Windows.Controls.Dock.Right);
            head.Children.Add(chips);
            head.Children.Add(Dropdown.Text("Downloads", 15, Theme.Primary, true));
            col.Children.Add(head);
            col.Children.Add(content);
            // Footer: Open folder
            var open = Theme.Hover(new Border { CornerRadius = new CornerRadius(14), Padding = new Thickness(12, 4, 12, 5), Margin = new Thickness(0, 8, 0, 0), HorizontalAlignment = HorizontalAlignment.Right, Child = Dropdown.Text("Open folder", 12.5, Theme.Primary, false), Cursor = Cursors.Hand }, Theme.Fill);
            open.MouseLeftButtonUp += (s, e) => { Dismiss(); Catalog.Open(Folder); };
            col.Children.Add(open);
            Root.Children.Add(col);
            Fill();
            Fit(col);
            // A download's ring moves on (a finished or new one: the panel redraws once)
            string shape = Shape();
            Action changed = () =>
            {
                if (closing) return;
                if (Shape() != shape) { shape = Shape(); Fill(); Fit(col); return; }
                foreach (Downloads.Item d in Active()) { Action<double> ring; if (rings.TryGetValue(d.Key, out ring)) ring(d.Frac); }
            };
            Downloads.Changed += changed;
            Deactivated += (s, e) => Dismiss();
            PreviewKeyDown += OnKey;
            Closed += (s, e) => { Downloads.Changed -= changed; QuickLook.Dismiss(); if (current == this) current = null; closedAt = DateTime.UtcNow; };
            MotionArea = "menus";
            Loaded += (s, e) => SpringIn(0.94);
        }

        // Downloads still running (from a browser or FDM: game launchers' installs aren't files here)
        static List<Downloads.Item> Active()
        {
            return Downloads.List.Where(d => !d.Finished && (d.Source == "Browser" || d.Source == "Firefox" || d.Source == "FDM")).ToList();
        }

        static string Shape() { return string.Join("|", Active().Select(d => d.Key).ToArray()); }

        // Exact size from the content, over the icon (letting WPF size these windows left them screen-wide)
        void Fit(FrameworkElement col)
        {
            col.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Size sz = new Size(col.DesiredSize.Width + col.Margin.Left + col.Margin.Right, col.DesiredSize.Height + col.Margin.Top + col.Margin.Bottom);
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
        }

        static IEnumerable<FileSystemInfo> Sorted(IEnumerable<FileSystemInfo> files)
        {
            switch (Sort)
            {
                case "kind": return files.OrderBy(f => f is DirectoryInfo ? "" : f.Extension.ToLowerInvariant()).ThenByDescending(When);
                case "name": return files.OrderBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase);
                default: return files.OrderByDescending(When);
            }
        }

        void Fill()
        {
            chips.Children.Clear();
            foreach (string[] c in new[] { new[] { "date", "Date" }, new[] { "kind", "Kind" }, new[] { "name", "Name" } })
            {
                string key = c[0];
                chips.Children.Add(Chip(c[1], Sort == key, () => Resort(key)));
            }
            content.Children.Clear();
            items.Clear();
            rings.Clear();
            order.Clear();
            List<FileSystemInfo> files = Newest(MaxToday + MaxEarlier + 6);
            List<Downloads.Item> active = Active();
            var today = Sorted(files.Where(f => When(f).Date == DateTime.Today)).Take(Math.Max(0, MaxToday - active.Count)).ToList();
            var earlier = Sorted(files.Where(f => When(f).Date != DateTime.Today)).Take(MaxEarlier).ToList();
            if (active.Count + today.Count > 0)
            {
                content.Children.Add(Keyed(Dropdown.Section("Today"), "today"));
                var grid = new UniformGrid { Columns = 4, HorizontalAlignment = HorizontalAlignment.Left };
                foreach (Downloads.Item d in active.Take(MaxToday)) grid.Children.Add(Running(d));
                foreach (FileSystemInfo f in today) grid.Children.Add(Tile(f));
                content.Children.Add(grid);
            }
            if (earlier.Count > 0)
            {
                content.Children.Add(Keyed(Dropdown.Section("Earlier"), "earlier"));
                foreach (FileSystemInfo f in earlier) content.Children.Add(Row(f));
            }
            if (content.Children.Count == 0) content.Children.Add(Keyed(Dropdown.Text("Nothing downloaded yet", 12.5, Theme.Secondary, false), "empty"));
            if (selected != null && !items.ContainsKey(selected)) selected = null;
            Mark();
        }

        static T Keyed<T>(T e, string key) where T : FrameworkElement { e.Tag = key; return e; }

        // Everything that glides on a new sort: the tiles, the rows and the section titles (keyed by path / name)
        IEnumerable<FrameworkElement> Moving()
        {
            foreach (UIElement c in content.Children)
            {
                var f = c as FrameworkElement;
                if (f == null) continue;
                if (f.Tag != null) yield return f;
                var grid = f as Panel;
                if (grid != null) foreach (UIElement t in grid.Children) { var g = t as FrameworkElement; if (g != null && g.Tag != null) yield return g; }
            }
        }

        void Resort(string key)
        {
            if (key == Sort) return;
            Settings.Set("stack_sort", key);
            var before = Flip.Places(content, Moving());
            Fill();
            if (Motion.On("menus")) Flip.Glide(content, Moving(), before, Motion.Ms("menus", 380), true);
        }

        // ---- the items

        static string Age(DateTime when, bool today)
        {
            TimeSpan t = DateTime.Now - when;
            if (today) return t.TotalMinutes < 1 ? "now" : t.TotalHours < 1 ? (int)t.TotalMinutes + " min" : (int)t.TotalHours + " h";
            return when.Date == DateTime.Today.AddDays(-1) ? "Yesterday" : t.TotalDays < 7 ? (int)Math.Ceiling(t.TotalDays) + " days" : when.ToString("d MMM");
        }

        // Today: a big preview, the name and the age under it
        Border Tile(FileSystemInfo f)
        {
            string path = f.FullName;
            var pic = new Grid { Width = PicW, Height = PicH, ClipToBounds = true, HorizontalAlignment = HorizontalAlignment.Center };
            pic.Children.Add(new Border { CornerRadius = new CornerRadius(8), Background = Theme.Fill });
            var ic = new Image { Width = 48, Height = 48 };
            RenderOptions.SetBitmapScalingMode(ic, BitmapScalingMode.HighQuality);
            pic.Children.Add(ic);
            IconWorker.Get(path, 96, img => ic.Source = img);
            bool now = true; // (a thumbnail already read is just shown: a new sort mustn't fade them all in again)
            if (f is FileInfo)
                Thumbs.Get(path, 192, thumb =>
                {
                    if (thumb == null) return;
                    var big = new Border { CornerRadius = new CornerRadius(8), Background = new ImageBrush(thumb) { Stretch = Stretch.UniformToFill }, Opacity = now ? 1 : 0 };
                    pic.Children.Add(big);
                    if (!now) Fade(big, 1, 180); // (fades in over the icon when it's read)
                });
            now = false;
            return Item(path, Under(pic, f.Name, Age(When(f), true)), true);
        }

        static StackPanel Under(FrameworkElement pic, string name, string age)
        {
            var label = Dropdown.Text(name, 11.5, Theme.Primary, false);
            label.TextTrimming = TextTrimming.CharacterEllipsis;
            label.TextAlignment = TextAlignment.Center;
            label.HorizontalAlignment = HorizontalAlignment.Center;
            label.MaxWidth = Cell - 10;
            label.Margin = new Thickness(0, 5, 0, 0);
            var ago = Dropdown.Text(age, 10.5, Theme.Secondary, false);
            ago.HorizontalAlignment = HorizontalAlignment.Center;
            var st = new StackPanel();
            st.Children.Add(pic);
            st.Children.Add(label);
            st.Children.Add(ago);
            return st;
        }

        // A file still downloading: its ring fills as it goes (no clicks: it isn't a file yet)
        Border Running(Downloads.Item d)
        {
            var pic = new Grid { Width = PicW, Height = PicH, HorizontalAlignment = HorizontalAlignment.Center };
            pic.Children.Add(new Border { CornerRadius = new CornerRadius(8), Background = Theme.Fill });
            pic.Children.Add(new Ellipse { Width = 36, Height = 36, Stroke = Theme.Fill, StrokeThickness = 3.5 });
            var arc = new System.Windows.Shapes.Path { Width = 36, Height = 36, Stroke = Theme.Accent, StrokeThickness = 3.5, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
            pic.Children.Add(arc);
            Action<double> ring = frac => arc.Data = Arc(frac < 0 ? 0.08 : frac, 16.25, 18);
            ring(d.Frac);
            rings[d.Key] = ring;
            var tile = new Border { Width = Cell, Padding = new Thickness(0, 4, 0, 6), CornerRadius = new CornerRadius(10), Child = Under(pic, d.Name, d.Frac >= 0 ? (int)(d.Frac * 100) + "%" : "Downloading"), Tag = "dl:" + d.Key, ToolTip = d.Name };
            return tile;
        }

        internal static Geometry Arc(double frac, double r, double c) // (also the Batteries widget's rings)
        {
            frac = Math.Max(0.001, Math.Min(0.999, frac));
            double a = frac * 2 * Math.PI;
            var g = new PathGeometry();
            var fig = new PathFigure { StartPoint = new Point(c, c - r), IsClosed = false };
            fig.Segments.Add(new ArcSegment(new Point(c + r * Math.Sin(a), c - r * Math.Cos(a)), new Size(r, r), 0, frac > 0.5, SweepDirection.Clockwise, true));
            g.Figures.Add(fig);
            g.Freeze();
            return g;
        }

        // Earlier: a compact row, the age on the right
        Border Row(FileSystemInfo f)
        {
            string path = f.FullName;
            var ic = new Image { Width = 20, Height = 20, Margin = new Thickness(0, 0, 10, 0) };
            RenderOptions.SetBitmapScalingMode(ic, BitmapScalingMode.HighQuality);
            IconWorker.Get(path, 40, img => ic.Source = img);
            DockPanel.SetDock(ic, System.Windows.Controls.Dock.Left);
            var age = Dropdown.Text(Age(When(f), false), 11.5, Theme.Secondary, false);
            age.Margin = new Thickness(10, 0, 0, 0);
            DockPanel.SetDock(age, System.Windows.Controls.Dock.Right);
            var name = Dropdown.Text(f.Name, 12.5, Theme.Primary, false);
            name.TextTrimming = TextTrimming.CharacterEllipsis;
            name.VerticalAlignment = VerticalAlignment.Center;
            var dp = new DockPanel();
            dp.Children.Add(ic);
            dp.Children.Add(age);
            dp.Children.Add(name);
            return Item(path, dp, false);
        }

        // A file's tile or row: click selects, double-click opens, drag takes it out, right-click for more
        Border Item(string path, FrameworkElement child, bool tile)
        {
            var b = new Border { CornerRadius = new CornerRadius(tile ? 10 : 7), Padding = tile ? new Thickness(0, 4, 0, 6) : new Thickness(8, 5, 8, 5), Background = Brushes.Transparent, Child = child, Tag = path, ToolTip = Path.GetFileName(path) };
            if (tile) b.Width = Cell;
            items[path] = b;
            order.Add(path);
            var hint = Dropdown.Text(Path.GetFileName(path), 12, Theme.Primary, true);
            hint.MaxWidth = 240; hint.TextWrapping = TextWrapping.Wrap;
            var picture = new Image { MaxWidth = 240, MaxHeight = 150, Margin = new Thickness(0, 0, 0, 7), Visibility = Visibility.Collapsed };
            var peek = new StackPanel();
            peek.Children.Add(picture); peek.Children.Add(hint);
            peek.Children.Add(Dropdown.Text("Space · Quick Look", 11.5, Theme.Secondary, false));
            var tip = new ToolTip { Content = peek, Placement = PlacementMode.Right, Padding = new Thickness(12, 8, 12, 8),
                Background = Theme.Bar };
            b.ToolTip = tip;
            ToolTipService.SetInitialShowDelay(b, 500);
            ToolTipService.SetBetweenShowDelay(b, 0);
            tip.Opened += (s, e) =>
            {
                if (!File.Exists(path)) return;
                Thumbs.Get(path, 240, image =>
                {
                    if (image == null || !tip.IsOpen) return;
                    picture.Source = image;
                    picture.Visibility = Visibility.Visible;
                });
            };
            tip.Closed += (s, e) => { picture.Source = null; picture.Visibility = Visibility.Collapsed; };
            b.MouseEnter += (s, e) => { if (selected != path) b.Background = Theme.FillHover; };
            b.MouseLeave += (s, e) => { if (selected != path) b.Background = Brushes.Transparent; };
            Point down = new Point(double.NaN, 0);
            b.MouseLeftButtonDown += (s, e) =>
            {
                if (e.ClickCount >= 2) { down.X = double.NaN; Dismiss(); Catalog.Open(path); return; }
                down = e.GetPosition(this);
                Select(path);
            };
            b.MouseMove += (s, e) =>
            {
                if (double.IsNaN(down.X) || e.LeftButton != MouseButtonState.Pressed || (e.GetPosition(this) - down).Length < 6) return;
                down.X = double.NaN;
                // Drag out: the file goes wherever it's dropped (a folder, an app, a chat)
                DragOut.Start(new[] { path }, null); // a helper running as you does the drag (admin windows can't drag into normal apps)
            };
            b.MouseLeftButtonUp += (s, e) => down.X = double.NaN;
            b.MouseRightButtonUp += (s, e) =>
            {
                Select(path);
                POINT p;
                Native.GetCursorPos(out p);
                var rows = new List<GlassMenu.Row>
                {
                    new GlassMenu.Row("Open", () => { Dismiss(); Catalog.Open(path); }),
                    new GlassMenu.Row("Quick Look", () => Look(path)),
                    new GlassMenu.Row("Show in Folder", () => { Dismiss(); Search.Reveal(new Hit { File = path }); }),
                    new GlassMenu.Row("Copy", () => { var list = new System.Collections.Specialized.StringCollection(); list.Add(path); Clipboard.SetFileDropList(list); }),
                };
                GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi), false, true);
                e.Handled = true;
            };
            return b;
        }

        void Select(string path)
        {
            selected = path;
            Mark();
            if (QuickLook.Open) QuickLook.Go(path); // (Quick Look follows the selection)
        }

        // Quick Look on a file here: steps through the files as shown, opens from where its tile is
        void Look(string path)
        {
            Rect? from = null;
            Border b;
            try { if (items.TryGetValue(path, out b) && b.IsLoaded) { Point p = b.PointToScreen(new Point(0, 0)); from = new Rect(p.X / Dpi, p.Y / Dpi, b.ActualWidth, b.ActualHeight); } }
            catch { }
            QuickLook.Toggle(path, order, from);
        }

        void Mark() { foreach (var kv in items) kv.Value.Background = kv.Key == selected ? Theme.Selected : Brushes.Transparent; }

        static Border Chip(string text, bool on, Action click)
        {
            var b = new Border { CornerRadius = new CornerRadius(11), Padding = new Thickness(10, 2, 10, 3), Margin = new Thickness(5, 0, 0, 0), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, Child = Dropdown.Text(text, 11.5, on ? Theme.OnInk : Theme.Primary, on) };
            if (on) b.Background = Theme.OnFill; else Theme.Hover(b, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
            return b;
        }

        // Space: Quick Look; Enter: open; arrows: the next / previous file; Esc: Quick Look first, then the stack
        void OnKey(object s, KeyEventArgs e)
        {
            if (e.Key == Key.Escape) { if (QuickLook.Open) QuickLook.Dismiss(); else Dismiss(); e.Handled = true; }
            else if (e.Key == Key.Space && selected != null) { Look(selected); e.Handled = true; }
            else if (e.Key == Key.Enter && selected != null) { string p = selected; Dismiss(); Catalog.Open(p); e.Handled = true; }
            else if (e.Key == Key.Left || e.Key == Key.Right || e.Key == Key.Up || e.Key == Key.Down)
            {
                if (order.Count == 0) return;
                int i = selected == null ? -1 : order.IndexOf(selected);
                int step = e.Key == Key.Left || e.Key == Key.Up ? -1 : 1;
                Select(order[Math.Max(0, Math.Min(order.Count - 1, i < 0 ? 0 : i + step))]);
                e.Handled = true;
            }
        }

        // --perf (NcwPerf): a new sort, Quick Look on the first file, as a click or Space would
        internal static void PerfStep(string what)
        {
            if (current == null) return;
            if (what == "look") { if (current.order.Count > 0) { current.Select(current.order[0]); current.Look(current.order[0]); } }
            else current.Resort(what);
        }

        // Self-check: the ages under the files and the download ring's arc
        public static string LookCheck()
        {
            DateTime now = DateTime.Now;
            bool ages = Age(now.AddMinutes(-5), true) == "5 min" && Age(now.AddSeconds(-20), true) == "now" && Age(now.AddHours(-3), true) == "3 h"
                && Age(DateTime.Today.AddDays(-1).AddHours(12), false) == "Yesterday";
            var three = Arc(0.75, 16, 18) as PathGeometry; // three quarters: the long way round, ending at the left
            var seg = three.Figures[0].Segments[0] as ArcSegment;
            bool ring = seg.IsLargeArc && Math.Abs(seg.Point.X - 2) < 0.01 && Math.Abs(seg.Point.Y - 18) < 0.01 && !((ArcSegment)((PathGeometry)Arc(0.25, 16, 18)).Figures[0].Segments[0]).IsLargeArc;
            return (ages && ring ? "PASS" : "FAIL") + " downloads stack: file ages and the download ring";
        }

        void Dismiss()
        {
            if (closing) return;
            closing = true;
            QuickLook.Dismiss();
            SpringOut(0.96, Close);
        }
    }
}
