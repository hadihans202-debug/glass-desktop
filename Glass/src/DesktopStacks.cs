// Desktop Stacks: this week's downloads and the files on the Desktop (yours + Public) as piles by kind, in a desktop widget
// (Windows' desktop can't draw piles itself, and Glass never injects into Explorer). Each pile is fanned cards in its
// kind's colour with its icon and count; hovering scrubs through its files' thumbnails. Click a pile: its files fan out
// along an arc; click one to open it, drag it out, right-click for Open / Show in Folder / Move to Trash; click the
// header (or the widget) to fold them back into the pile. A new file drops onto its pile with a small bounce. Live: a FileSystemWatcher on both desktop folders (debounced), no polling; animations run
// only while you click.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    public class DesktopStacksWidget : WidgetWindow
    {
        public override string Key { get { return "stacks"; } }
        public static string[] Folders = { Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), Environment.GetFolderPath(Environment.SpecialFolder.CommonDesktopDirectory) };
        const int Max = 10; // files fanned out of a pile along its arc (the rest: "Show all in Explorer")

        // In display order; anything else is "Other", folders are "Folders"
        static readonly string[][] Kinds =
        {
            new[] { "Images", "jpg", "jpeg", "jfif", "png", "gif", "bmp", "webp", "heic", "heif", "avif", "tif", "tiff", "svg", "ico", "raw", "dng", "cr2", "nef", "arw" },
            new[] { "Documents", "pdf", "doc", "docx", "dot", "dotx", "xls", "xlsx", "xlsm", "csv", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "epub", "one", "xps" },
            new[] { "Videos", "mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "flv", "mpg", "mpeg", "3gp", "ts" },
            new[] { "Audio", "mp3", "wav", "flac", "aac", "m4a", "ogg", "opus", "wma", "aiff", "mid" },
            new[] { "Archives", "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab" },
            new[] { "Installers", "exe", "msi", "msix", "msixbundle", "appx", "appxbundle" },
            new[] { "Shortcuts", "lnk", "url", "website", "appref-ms" },
        };
        static readonly string[] Order = Kinds.Select(k => k[0]).Concat(new[] { "Folders", "Other" }).ToArray();

        public static string KindOf(string name, bool folder)
        {
            if (folder) return "Folders";
            string x = Path.GetExtension(name).TrimStart('.').ToLowerInvariant();
            foreach (string[] k in Kinds) if (Array.IndexOf(k, x, 1) > 0) return k[0];
            return "Other";
        }

        // Piles in display order, newest file first in each; shortcuts left out unless asked for (they're apps)
        public static List<KeyValuePair<string, List<FileSystemInfo>>> Group(IEnumerable<FileSystemInfo> files, bool shortcuts)
        {
            return files.GroupBy(f => KindOf(f.Name, f is DirectoryInfo))
                .Where(g => shortcuts || g.Key != "Shortcuts")
                .OrderBy(g => Array.IndexOf(Order, g.Key))
                .Select(g => new KeyValuePair<string, List<FileSystemInfo>>(g.Key, g.OrderByDescending(Time).ToList())).ToList();
        }

        static DateTime Time(FileSystemInfo f) { return f.CreationTime > f.LastWriteTime ? f.CreationTime : f.LastWriteTime; }

        // ---- round 5: how a pile looks and moves (pure, for the self-check)

        // Each kind's colour and type icon (Segoe Fluent Icons)
        public static Color ColourOf(string kind)
        {
            switch (kind)
            {
                case "Downloads": return Color.FromRgb(48, 190, 88);
                case "Images": return Color.FromRgb(191, 90, 242);
                case "Documents": return Color.FromRgb(10, 132, 255);
                case "Videos": return Color.FromRgb(255, 69, 58);
                case "Audio": return Color.FromRgb(255, 55, 95);
                case "Archives": return Color.FromRgb(172, 142, 104);
                case "Installers": return Color.FromRgb(94, 92, 230);
                case "Shortcuts": return Color.FromRgb(100, 160, 255);
                case "Folders": return Color.FromRgb(50, 173, 230);
                default: return Color.FromRgb(142, 142, 147);
            }
        }
        static string GlyphOf(string kind)
        {
            switch (kind)
            {
                case "Downloads": return "\uE896";
                case "Images": return "\uE91B";
                case "Documents": return "\uE8A5";
                case "Videos": return "\uE714";
                case "Audio": return "\uE8D6";
                case "Archives": return "\uE7B8";
                case "Installers": return "\uECAA";
                case "Shortcuts": return "\uE71B";
                case "Folders": return "\uE8B7";
                default: return "\uE7C3";
            }
        }

        // Hovering across a pile scrubs its newest files: which one is under x (0..width)
        public static int Scrub(double x, double width, int count)
        {
            if (count <= 0 || width <= 0) return -1;
            return Math.Max(0, Math.Min(count - 1, (int)(x / width * count)));
        }

        // A fanned-open pile's rows bow out along an arc: row i of n is pushed right (most in the middle) and turned a little
        public static Point Arc(int i, int n)
        {
            if (n <= 1) return new Point(0, 0);
            double t = (double)i / (n - 1);
            return new Point(Bow * Math.Sin(Math.PI * t), (t - 0.5) * 2 * Tilt);
        }
        const double Bow = 26, Tilt = 3; // px at the middle of the arc; degrees at its ends

        public static string Check()
        {
            bool kinds = KindOf("a.JPG", false) == "Images" && KindOf("r.pdf", false) == "Documents" && KindOf("x.docx", false) == "Documents" &&
                KindOf("m.mkv", false) == "Videos" && KindOf("s.flac", false) == "Audio" && KindOf("b.tar.gz", false) == "Archives" &&
                KindOf("setup.msi", false) == "Installers" && KindOf("App.lnk", false) == "Shortcuts" && KindOf("site.url", false) == "Shortcuts" &&
                KindOf("Photos.zip", true) == "Folders" && KindOf("README", false) == "Other" && KindOf("x.xyz", false) == "Other" && KindOf(".png", false) == "Images";
            var files = new FileSystemInfo[] { new FileInfo(@"C:\x\n.xyz"), new FileInfo(@"C:\x\a.lnk"), new DirectoryInfo(@"C:\x\Work"), new FileInfo(@"C:\x\b.pdf"), new FileInfo(@"C:\x\c.png"), new FileInfo(@"C:\x\d.png") };
            var g = Group(files, false);
            bool piles = string.Join(",", g.Select(p => p.Key + p.Value.Count)) == "Images2,Documents1,Folders1,Other1" && Group(files, true).Any(p => p.Key == "Shortcuts");
            bool scrub = Scrub(0, 76, 5) == 0 && Scrub(75.9, 76, 5) == 4 && Scrub(38, 76, 5) == 2 && Scrub(200, 76, 5) == 4 && Scrub(10, 76, 0) == -1;
            bool arc = Arc(0, 5) == new Point(0, -Tilt) && Math.Abs(Arc(2, 5).X - Bow) < 0.001 && Arc(2, 5).Y == 0 && Math.Abs(Arc(4, 5).X) < 0.001 && Arc(0, 1) == new Point(0, 0);
            bool look = ColourOf("Images") != ColourOf("Documents") && ColourOf("Whatever") == ColourOf("Other") && GlyphOf("Folders") != GlyphOf("Other");
            return (kinds && piles && scrub && arc && look ? "PASS" : "FAIL") + " desktop stacks: files grouped by kind, in order, shortcuts optional; scrub, arc and colours";
        }

        string open; // the fanned-out pile, or null
        Point openFrom; // where that pile sits in the Body (the fan grows out of it and folds back into it)
        Action pressed; // what the current click is on (a pile, the header): run if it was a click, not a drag
        bool dirty, folding, loaded; // loaded: the first read is in (until then the widget shows just its header)
        List<KeyValuePair<string, List<FileSystemInfo>>> piles = new List<KeyValuePair<string, List<FileSystemInfo>>>();
        readonly Dictionary<string, string> newest = new Dictionary<string, string>(); // each pile's newest file last drawn (a new one bounces in)
        readonly DispatcherTimer settle = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(600) };
        readonly List<FileSystemWatcher> watchers = new List<FileSystemWatcher>();
        static string[] Watched { get { return Folders.Concat(new[] { Stack.Folder }).Where(d => !string.IsNullOrEmpty(d)).Distinct(StringComparer.OrdinalIgnoreCase).ToArray(); } }

        public DesktopStacksWidget()
        {
            Unhook(() => { foreach (FileSystemWatcher w in watchers) w.Dispose(); });
            PreviewMouseLeftButtonDown += (s, e) => pressed = null; // (the window sees the press before the pile does)
            settle.Tick += (s, e) => { settle.Stop(); if (Body.IsVisible) Refresh(); else dirty = true; }; // (Body: also lent to the gallery)
            Body.IsVisibleChanged += (s, e) => { if (Body.IsVisible && dirty) Refresh(); };
            foreach (string d in Watched)
                try
                {
                    if (!Directory.Exists(d)) continue;
                    var w = new FileSystemWatcher(d) { NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName };
                    FileSystemEventHandler changed = (s, e) => Dispatcher.BeginInvoke(new Action(() => { settle.Stop(); settle.Start(); }));
                    w.Created += changed; w.Deleted += changed;
                    w.Renamed += (s, e) => changed(s, e);
                    w.EnableRaisingEvents = true;
                    watchers.Add(w);
                }
                catch (Exception ex) { Log.Write("desktop stacks watch: " + ex.GetType().Name); } // (messages hold the folder's path)
            Build(-1); // (an empty widget at once; the files come from Refresh, off the UI thread: a big Downloads folder mustn't hold up Glass's start)
            Refresh();
        }

        protected override void OnClick()
        {
            Action p = pressed;
            pressed = null;
            if (p != null) p();
            else if (open != null) Collapse();
            else Catalog.Open(Folders[0]);
        }

        protected override List<GlassMenu.Row> MenuRows()
        {
            bool sc = Settings.On("stacks_shortcuts", false);
            return new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Open Desktop Folder", () => Catalog.Open(Folders[0])),
                new GlassMenu.Row(sc ? "Hide Shortcuts" : "Show Shortcuts", () => { Settings.Set("stacks_shortcuts", sc ? "0" : "1"); Refresh(); }),
                GlassMenu.Row.Line,
                new GlassMenu.Row(IconsShown() ? "Hide Desktop Icons" : "Show Desktop Icons", ToggleIcons),
            };
        }

        public void Expand(string kind)
        {
            FrameworkElement from = Body.Children.OfType<Panel>().SelectMany(g => g.Children.OfType<FrameworkElement>()).FirstOrDefault(x => (x.Tag as string) == kind);
            openFrom = from != null && Body.IsLoaded ? from.TranslatePoint(new Point(from.ActualWidth / 2, 34), Body) : new Point(Body.ActualWidth / 2, 40);
            open = kind;
            Build(0);
        }

        // Folds back: the rows fly into the pile (transforms only), then the piles return with that one settling
        public void Collapse()
        {
            if (open == null || folding) return;
            var rows = Fan();
            int ms = Motion.On("widgets") ? Motion.Ms("widgets", 230) : 0;
            if (ms <= 0 || rows.Count == 0) { string was = open; open = null; Build(-2, was); return; }
            folding = true;
            Body.UpdateLayout();
            int left = rows.Count;
            foreach (FrameworkElement r in rows)
            {
                Point c = Centre(r);
                var g = (TransformGroup)r.RenderTransform;
                var move = (TranslateTransform)g.Children[2];
                var ease = new CubicEase { EasingMode = EasingMode.EaseIn };
                var tx = new DoubleAnimation(openFrom.X - c.X, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                var ty = new DoubleAnimation(openFrom.Y - c.Y, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                var sc = new DoubleAnimation(0.35, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                fade.Completed += (s, e) => { if (--left == 0) { folding = false; string was = open; open = null; Build(-2, was); } };
                move.BeginAnimation(TranslateTransform.XProperty, tx);
                move.BeginAnimation(TranslateTransform.YProperty, ty);
                ((ScaleTransform)g.Children[0]).BeginAnimation(ScaleTransform.ScaleXProperty, sc);
                ((ScaleTransform)g.Children[0]).BeginAnimation(ScaleTransform.ScaleYProperty, sc);
                r.BeginAnimation(OpacityProperty, fade);
            }
        }

        // The files, read off the UI thread (Downloads can hold thousands), then drawn
        void Refresh()
        {
            dirty = false;
            bool sc = Settings.On("stacks_shortcuts", false);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var read = Read(sc);
                Dispatcher.BeginInvoke(new Action(() => { piles = read; loaded = true; if (!folding) Build(-1); }));
            });
        }

        // The piles: Downloads (what came in this week) first, then the Desktop's files by kind
        static List<KeyValuePair<string, List<FileSystemInfo>>> Read(bool shortcuts)
        {
            var list = Group(Load(), shortcuts);
            try
            {
                DateTime week = DateTime.Now.AddDays(-7);
                if (Directory.Exists(Stack.Folder))
                {
                    var recent = new DirectoryInfo(Stack.Folder).EnumerateFiles().Where(f => (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0 && Time(f) > week && !Partial(f.Name))
                        .OrderByDescending(Time).Take(60).Cast<FileSystemInfo>().ToList();
                    if (recent.Count > 0) list.Insert(0, new KeyValuePair<string, List<FileSystemInfo>>("Downloads", recent));
                }
            }
            catch (Exception e) { Log.Write("desktop stacks downloads: " + e.GetType().Name); }
            return list;
        }

        static bool Partial(string name) { string x = Path.GetExtension(name).ToLowerInvariant(); return x == ".crdownload" || x == ".part" || x == ".tmp" || x == ".partial" || x == ".download"; }

        static List<FileSystemInfo> Load()
        {
            var all = new List<FileSystemInfo>();
            foreach (string d in Folders.Distinct(StringComparer.OrdinalIgnoreCase))
                try
                {
                    if (!string.IsNullOrEmpty(d) && Directory.Exists(d))
                        all.AddRange(new DirectoryInfo(d).EnumerateFileSystemInfos().Where(f => (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0));
                }
                catch (Exception e) { Log.Write("desktop stacks: " + e.GetType().Name); }
            return all;
        }

        // anim: -1 a live update (a pile with a new file bounces), -2 the piles back (`settle` lands), 0 a pile fans open
        void Build(int anim, string settleKind = null)
        {
            int at = piles.FindIndex(p => p.Key == open);
            if (at < 0) open = null;
            Body.Children.Clear();
            if (open == null)
            {
                Body.Children.Add(Header("Desktop"));
                if (piles.Count == 0) { if (loaded) Body.Children.Add(Text("Nothing on the Desktop", 13, Theme.Secondary, FontWeights.Normal)); newest.Clear(); return; }
                var grid = new UniformGrid { Columns = 3 };
                foreach (var p in piles)
                {
                    string was, now = p.Value[0].FullName;
                    bool fresh = anim == -1 && newest.TryGetValue(p.Key, out was) && was != now;
                    newest[p.Key] = now;
                    grid.Children.Add(Pile(p.Key, p.Value, fresh ? 1 : anim == -2 && p.Key == settleKind ? 2 : 0));
                }
                Body.Children.Add(grid);
                return;
            }

            List<FileSystemInfo> files = piles[at].Value;
            string folder = open == "Downloads" ? Stack.Folder : Folders[0];
            var head = new DockPanel { Cursor = Cursors.Hand };
            var count = Text(files.Count.ToString(), 12, Theme.Secondary, FontWeights.Normal);
            count.VerticalAlignment = VerticalAlignment.Center;
            DockPanel.SetDock(count, System.Windows.Controls.Dock.Right);
            head.Children.Add(count);
            var back = Glyph("\uE76B", 11, Theme.Secondary);
            back.Margin = new Thickness(0, 1, 6, 0);
            head.Children.Add(back);
            head.Children.Add(Text(open.ToUpperInvariant(), 11, Theme.Secondary, FontWeights.SemiBold));
            var bar = Theme.Hover(new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(6, 3, 6, 3), Child = head, Margin = new Thickness(-6, -4, -6, 6) }, Brushes.Transparent);
            bar.PreviewMouseLeftButtonDown += (s, e) => pressed = Collapse;
            Body.Children.Add(bar);
            var fan = new StackPanel { Tag = "fan", Margin = new Thickness(0, 0, Bow + 4, 0) };
            int n = Math.Min(Max, files.Count);
            for (int i = 0; i < n; i++) fan.Children.Add(Tile(files[i], ColourOf(open)));
            Body.Children.Add(fan);
            if (files.Count > Max)
            {
                var more = Theme.Hover(new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(6, 4, 6, 5), Margin = new Thickness(-6, 4, -6, -4), Child = Text("Show all " + files.Count + " in Explorer  \u203A", 12, Theme.Primary, FontWeights.Normal) }, Brushes.Transparent);
                more.PreviewMouseLeftButtonDown += (s, e) => pressed = () => Catalog.Open(folder);
                Body.Children.Add(more);
            }
            // The arc: each row's resting transform; opening, they grow out of the pile to it (FLIP: one layout, then transforms)
            Body.UpdateLayout();
            int ms = Motion.On("widgets") && anim == 0 ? Motion.Ms("widgets", 420) : 0;
            List<FrameworkElement> rows = Fan();
            for (int i = 0; i < rows.Count; i++)
            {
                FrameworkElement r = rows[i];
                Point rest = Arc(i, rows.Count), c = Centre(r);
                var scale = new ScaleTransform(1, 1);
                var turn = new RotateTransform(rest.Y);
                var move = new TranslateTransform(rest.X, 0);
                var g = new TransformGroup();
                g.Children.Add(scale); g.Children.Add(turn); g.Children.Add(move);
                r.RenderTransformOrigin = new Point(0.5, 0.5);
                r.RenderTransform = g;
                if (ms <= 0) continue;
                var begin = TimeSpan.FromMilliseconds(Math.Min(160, i * 16));
                var ease = Motion.Smooth(ms);
                Grow(move, TranslateTransform.XProperty, openFrom.X - c.X, rest.X, ms, begin, ease);
                Grow(move, TranslateTransform.YProperty, openFrom.Y - c.Y, 0, ms, begin, ease);
                Grow(turn, RotateTransform.AngleProperty, 0, rest.Y, ms, begin, ease);
                Grow(scale, ScaleTransform.ScaleXProperty, 0.35, 1, ms, begin, ease);
                Grow(scale, ScaleTransform.ScaleYProperty, 0.35, 1, ms, begin, ease);
                Grow(r, OpacityProperty, 0, 1, (int)(ms * 0.5), begin, null);
            }
        }

        // --perf (NcwPerf): the first pile's kind; a file "landing" on it (its bounce, without touching the Desktop)
        internal string FirstPile { get { return piles.Count > 0 ? piles[0].Key : null; } }
        internal void PerfLand() { if (piles.Count == 0 || open != null) return; newest[piles[0].Key] = ""; Build(-1); }

        List<FrameworkElement> Fan()
        {
            var fan = Body.Children.OfType<StackPanel>().FirstOrDefault(x => (x.Tag as string) == "fan");
            return fan == null ? new List<FrameworkElement>() : fan.Children.OfType<FrameworkElement>().ToList();
        }

        // Where a row's middle sits in the Body by layout alone (its transform left out)
        Point Centre(FrameworkElement r)
        {
            var parent = (UIElement)VisualTreeHelper.GetParent(r);
            Point inParent = parent.TranslatePoint(new Point(0, 0), Body);
            Vector off = VisualTreeHelper.GetOffset(r);
            return new Point(inParent.X + off.X + r.ActualWidth / 2, inParent.Y + off.Y + r.ActualHeight / 2);
        }

        static void Grow(IAnimatable o, DependencyProperty p, double from, double to, int ms, TimeSpan begin, IEasingFunction ease)
        {
            o.BeginAnimation(p, new DoubleAnimation(from, to, TimeSpan.FromMilliseconds(ms)) { BeginTime = begin, EasingFunction = ease, FillBehavior = FillBehavior.HoldEnd });
        }

        // A pile: two cards fanned behind a front card in the kind's colour with its icon, the count on a badge, the name
        // under. Hovering scrubs through its newest files (their thumbnails on the front card, the name under).
        // effect: 1 a new file just landed (the card drops in with a small bounce), 2 it just folded back (settles)
        FrameworkElement Pile(string kind, List<FileSystemInfo> files, int effect)
        {
            Color c = ColourOf(kind);
            var pile = new Grid { Width = 76, Height = 68, Margin = new Thickness(0, 4, 0, 2) };
            double[] turn = { -9, 7 }, dx = { -6, 6 };
            for (int i = 0; i < 2; i++)
            {
                if (files.Count < 2 - i) continue; // (one file: a single card; two: one behind it)
                var back = new Border { Width = 48, Height = 48, CornerRadius = new CornerRadius(11), Background = WidgetWindow.Freeze(new SolidColorBrush(Color.FromArgb((byte)(i == 0 ? 110 : 170), c.R, c.G, c.B))), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 8) };
                var g = new TransformGroup();
                g.Children.Add(new RotateTransform(turn[i]));
                g.Children.Add(new TranslateTransform(dx[i], -2));
                back.RenderTransformOrigin = new Point(0.5, 1);
                back.RenderTransform = g;
                pile.Children.Add(back);
            }
            var face = new Grid();
            var glyph = Glyph(GlyphOf(kind), 23, Brushes.White);
            glyph.HorizontalAlignment = HorizontalAlignment.Center;
            face.Children.Add(glyph);
            var pic = new Image { Stretch = Stretch.UniformToFill, Visibility = Visibility.Collapsed };
            RenderOptions.SetBitmapScalingMode(pic, BitmapScalingMode.HighQuality);
            face.Children.Add(pic);
            var front = new Border { Width = 54, Height = 54, CornerRadius = new CornerRadius(12), Background = WidgetWindow.Freeze(new SolidColorBrush(c)), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 6), Child = face, ClipToBounds = true };
            face.Clip = new RectangleGeometry(new Rect(0, 0, 54, 54), 12, 12);
            pile.Children.Add(front);
            var badge = new Border { MinWidth = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = Brushes.White, Padding = new Thickness(5, 0, 5, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 2, 4, 0), RenderTransformOrigin = new Point(0.5, 0.5) };
            var num = Text(files.Count > 99 ? "99+" : files.Count.ToString(), 11, WidgetWindow.Freeze(new SolidColorBrush(c)), FontWeights.Bold);
            num.HorizontalAlignment = HorizontalAlignment.Center; num.VerticalAlignment = VerticalAlignment.Center;
            badge.Child = num;
            pile.Children.Add(badge);
            var col = new StackPanel();
            col.Children.Add(pile);
            var name = Text(kind, 12, Theme.Primary, FontWeights.SemiBold);
            name.HorizontalAlignment = HorizontalAlignment.Center;
            name.MaxWidth = 80;
            col.Children.Add(name);
            var b = Theme.Hover(new Border { CornerRadius = new CornerRadius(10), Padding = new Thickness(2, 2, 2, 6), Child = col, Cursor = Cursors.Hand, Tag = kind }, Brushes.Transparent);
            b.PreviewMouseLeftButtonDown += (s, e) => pressed = () => Expand(kind);
            // scrubbing: the newest 12; the shell thumbnail (Thumbs, off the UI thread, cached) or else the file's icon
            int shown = -1, k = Math.Min(12, files.Count);
            pile.MouseMove += (s, e) =>
            {
                int i = Scrub(e.GetPosition(pile).X, pile.ActualWidth, k);
                if (i == shown || i < 0) return;
                shown = i;
                string path = files[i].FullName;
                name.Text = files[i].Name;
                Action<ImageSource> icon = ic => { if (shown != i || ic == null) return; pic.Stretch = Stretch.Uniform; pic.Margin = new Thickness(9); pic.Source = ic; pic.Visibility = Visibility.Visible; glyph.Visibility = Visibility.Collapsed; };
                if (files[i] is DirectoryInfo) { IconWorker.Get(path, 64, icon); return; }
                Thumbs.Get(path, 112, t =>
                {
                    if (shown != i) return;
                    if (t == null) { IconWorker.Get(path, 64, icon); return; }
                    pic.Stretch = Stretch.UniformToFill; pic.Margin = new Thickness(0); pic.Source = t; pic.Visibility = Visibility.Visible; glyph.Visibility = Visibility.Collapsed;
                });
            };
            pile.MouseLeave += (s, e) => { shown = -1; name.Text = kind; pic.Visibility = Visibility.Collapsed; pic.Source = null; glyph.Visibility = Visibility.Visible; };
            if (effect == 1 && Motion.On("widgets")) Land(front, badge);
            if (effect == 2 && Motion.On("widgets"))
            {
                var s2 = new ScaleTransform(0.88, 0.88);
                pile.RenderTransformOrigin = new Point(0.5, 0.6);
                pile.RenderTransform = s2;
                var a = new DoubleAnimation(0.88, 1, TimeSpan.FromMilliseconds(Motion.Ms("widgets", 380))) { EasingFunction = Motion.Smooth(Motion.Ms("widgets", 380)) };
                s2.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                s2.BeginAnimation(ScaleTransform.ScaleYProperty, a);
            }
            return b;
        }

        // A new file lands on its pile: the front card drops in with a small bounce, the count pops
        static void Land(Border front, Border badge)
        {
            int ms = Motion.Ms("widgets", 520);
            var fall = new TranslateTransform(0, -22);
            front.RenderTransform = fall;
            fall.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-22, 0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new BounceEase { Bounces = 1, Bounciness = 3, EasingMode = EasingMode.EaseOut } });
            front.BeginAnimation(OpacityProperty, new DoubleAnimation(0.3, 1, TimeSpan.FromMilliseconds(ms * 0.4)));
            var pop = new ScaleTransform(1, 1);
            badge.RenderTransform = pop;
            var p = new DoubleAnimation(1.35, 1, TimeSpan.FromMilliseconds(ms * 0.7)) { BeginTime = TimeSpan.FromMilliseconds(ms * 0.35), EasingFunction = new BackEase { Amplitude = 0.4, EasingMode = EasingMode.EaseOut } };
            pop.BeginAnimation(ScaleTransform.ScaleXProperty, p);
            pop.BeginAnimation(ScaleTransform.ScaleYProperty, p);
        }

        // A file in a fanned-open pile: its thumbnail and name; click opens, drag drags it out (as you), right-click for more
        FrameworkElement Tile(FileSystemInfo f, Color c)
        {
            string path = f.FullName;
            var row = new DockPanel();
            var pic = new Image { Width = 32, Height = 32, Stretch = Stretch.UniformToFill, Clip = new RectangleGeometry(new Rect(0, 0, 32, 32), 7, 7), Margin = new Thickness(0, 0, 10, 0) };
            RenderOptions.SetBitmapScalingMode(pic, BitmapScalingMode.HighQuality);
            DockPanel.SetDock(pic, System.Windows.Controls.Dock.Left);
            row.Children.Add(pic);
            row.Children.Add(new TextBlock { Text = f.Name, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center });
            Action<ImageSource> icon = ic => { if (ic != null && pic.Source == null) { pic.Stretch = Stretch.Uniform; pic.Source = ic; } };
            IconWorker.Get(path, 64, icon);
            if (f is FileInfo) Thumbs.Get(path, 96, t => { if (t != null) { pic.Stretch = Stretch.UniformToFill; pic.Source = t; } });
            var tile = Theme.Hover(new Border { CornerRadius = new CornerRadius(9), Padding = new Thickness(5, 3, 8, 3), Margin = new Thickness(-5, 0, 0, 2), Child = row, ToolTip = f.Name }, Brushes.Transparent);
            Point down = new Point(double.NaN, 0);
            tile.MouseLeftButtonDown += (s, e) => { down = e.GetPosition(this); e.Handled = true; }; // (handled: not a drag of the widget)
            tile.MouseMove += (s, e) =>
            {
                if (double.IsNaN(down.X) || e.LeftButton != MouseButtonState.Pressed || (e.GetPosition(this) - down).Length < 6) return;
                down.X = double.NaN;
                DragOut.Start(new[] { path }, null); // a helper running as you does the drag (admin windows can't drag into normal apps)
            };
            tile.MouseLeftButtonUp += (s, e) => { if (double.IsNaN(down.X)) return; down.X = double.NaN; Catalog.Open(path); };
            tile.MouseRightButtonUp += (s, e) =>
            {
                POINT p;
                Native.GetCursorPos(out p);
                GlassMenu.Show(new List<GlassMenu.Row>
                {
                    new GlassMenu.Row("Open", () => Catalog.Open(path)),
                    new GlassMenu.Row("Show in Folder", () => Search.Reveal(new Hit { File = path })),
                    GlassMenu.Row.Line,
                    new GlassMenu.Row("Move to Trash", () => DragOut.Trash(new List<string> { path })), // recycled as you; the watcher redraws
                }, new Point(p.X / Dpi, p.Y / Dpi), false, true);
                e.Handled = true;
            };
            return tile;
        }

        // ---------------------------------------------------------------- Explorer's own "Show desktop icons"

        static IntPtr DefView()
        {
            IntPtr v = Native.FindWindowEx(Native.FindWindow("Progman", null), IntPtr.Zero, "SHELLDLL_DefView", null);
            if (v == IntPtr.Zero)
                Native.EnumWindows((h, l) => { v = Native.FindWindowEx(h, IntPtr.Zero, "SHELLDLL_DefView", null); return v == IntPtr.Zero; }, IntPtr.Zero);
            return v;
        }

        const string Advanced = @"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

        static bool IconsShown()
        {
            IntPtr list = Native.FindWindowEx(DefView(), IntPtr.Zero, "SysListView32", null);
            if (list != IntPtr.Zero) return Native.IsWindowVisible(list);
            object v = Microsoft.Win32.Registry.GetValue(@"HKEY_CURRENT_USER\" + Advanced, "HideIcons", 0);
            return !(v is int && (int)v == 1);
        }

        // Only when the owner picks it: Explorer's own toggle (it saves HideIcons itself, like its desktop menu does)
        static void ToggleIcons()
        {
            try
            {
                IntPtr v = DefView();
                if (v != IntPtr.Zero) { Native.PostMessage(v, 0x111, (IntPtr)0x7402, IntPtr.Zero); return; } // WM_COMMAND: View > Show desktop icons
                bool shown = IconsShown();
                using (var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(Advanced)) k.SetValue("HideIcons", shown ? 1 : 0, Microsoft.Win32.RegistryValueKind.DWord); // (no desktop window: applies when Explorer starts)
            }
            catch (Exception e) { Log.Write(e); }
        }
    }
}
