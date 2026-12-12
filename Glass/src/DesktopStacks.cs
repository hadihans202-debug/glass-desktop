// Desktop Stacks: the files on the Desktop (yours + Public) as piles by kind, in a desktop widget (Windows' desktop
// can't draw piles itself, and Glass never injects into Explorer). Click a pile: it fans out in place into a grid of its
// files; click one to open it, drag it out, right-click for Open / Show in Folder / Move to Trash; click the pile's
// header to fold it back. Live: a FileSystemWatcher on both desktop folders (debounced), no polling; animations run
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
        const int Max = 18; // files shown in a fanned-out pile (the rest: "Show all in Explorer")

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

        public static string Check()
        {
            bool kinds = KindOf("a.JPG", false) == "Images" && KindOf("r.pdf", false) == "Documents" && KindOf("x.docx", false) == "Documents" &&
                KindOf("m.mkv", false) == "Videos" && KindOf("s.flac", false) == "Audio" && KindOf("b.tar.gz", false) == "Archives" &&
                KindOf("setup.msi", false) == "Installers" && KindOf("App.lnk", false) == "Shortcuts" && KindOf("site.url", false) == "Shortcuts" &&
                KindOf("Photos.zip", true) == "Folders" && KindOf("README", false) == "Other" && KindOf("x.xyz", false) == "Other" && KindOf(".png", false) == "Images";
            var files = new FileSystemInfo[] { new FileInfo(@"C:\x\n.xyz"), new FileInfo(@"C:\x\a.lnk"), new DirectoryInfo(@"C:\x\Work"), new FileInfo(@"C:\x\b.pdf"), new FileInfo(@"C:\x\c.png"), new FileInfo(@"C:\x\d.png") };
            var g = Group(files, false);
            bool piles = string.Join(",", g.Select(p => p.Key + p.Value.Count)) == "Images2,Documents1,Folders1,Other1" && Group(files, true).Any(p => p.Key == "Shortcuts");
            return (kinds && piles ? "PASS" : "FAIL") + " desktop stacks: files grouped by kind, in order, shortcuts optional";
        }

        string open; // the fanned-out pile, or null
        Action pressed; // what the current click is on (a pile, the header): run if it was a click, not a drag
        bool dirty;
        readonly DispatcherTimer settle = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(600) };
        readonly List<FileSystemWatcher> watchers = new List<FileSystemWatcher>();

        public DesktopStacksWidget()
        {
            Unhook(() => { foreach (FileSystemWatcher w in watchers) w.Dispose(); });
            PreviewMouseLeftButtonDown += (s, e) => pressed = null; // (the window sees the press before the pile does)
            settle.Tick += (s, e) => { settle.Stop(); if (Body.IsVisible) Build(-1); else dirty = true; }; // (Body: also lent to the gallery)
            Body.IsVisibleChanged += (s, e) => { if (Body.IsVisible && dirty) Build(-1); };
            foreach (string d in Folders.Distinct(StringComparer.OrdinalIgnoreCase))
                try
                {
                    if (string.IsNullOrEmpty(d) || !Directory.Exists(d)) continue;
                    var w = new FileSystemWatcher(d) { NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName };
                    FileSystemEventHandler changed = (s, e) => Dispatcher.BeginInvoke(new Action(() => { settle.Stop(); settle.Start(); }));
                    w.Created += changed; w.Deleted += changed;
                    w.Renamed += (s, e) => changed(s, e);
                    w.EnableRaisingEvents = true;
                    watchers.Add(w);
                }
                catch (Exception ex) { Log.Write("desktop stacks watch: " + ex.GetType().Name); } // (messages hold the folder's path)
            Build(-1);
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
                new GlassMenu.Row(sc ? "Hide Shortcuts" : "Show Shortcuts", () => { Settings.Set("stacks_shortcuts", sc ? "0" : "1"); Build(-1); }),
                GlassMenu.Row.Line,
                new GlassMenu.Row(IconsShown() ? "Hide Desktop Icons" : "Show Desktop Icons", ToggleIcons),
            };
        }

        public void Expand(string kind) { open = kind; Build(Order.Length); }
        public void Collapse() { open = null; Build(-2); }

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

        // anim: -1 none (a live update), -2 piles pop back in, otherwise the files fly out of the opened pile
        void Build(int anim)
        {
            dirty = false;
            var piles = Group(Load(), Settings.On("stacks_shortcuts", false));
            int at = piles.FindIndex(p => p.Key == open);
            if (at < 0) open = null;
            double cell = Body.ActualWidth > 0 ? Body.ActualWidth / 3 : 84;
            Body.Children.Clear();
            if (open == null)
            {
                Body.Children.Add(Header("Desktop"));
                if (piles.Count == 0) { Body.Children.Add(Text("Nothing on the Desktop", 13, Theme.Secondary, FontWeights.Normal)); return; }
                var grid = new UniformGrid { Columns = 3 };
                for (int i = 0; i < piles.Count; i++)
                {
                    FrameworkElement p = Pile(piles[i].Key, piles[i].Value);
                    if (anim == -2) Pop(p, 0, 0, 0.8, i * 18);
                    grid.Children.Add(p);
                }
                Body.Children.Add(grid);
                return;
            }

            List<FileSystemInfo> files = piles[at].Value;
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
            var fan = new UniformGrid { Columns = 3 };
            for (int i = 0; i < Math.Min(Max, files.Count); i++)
            {
                FrameworkElement t = Tile(files[i], open == "Images");
                if (anim >= 0) Pop(t, (at % 3 - i % 3) * cell, (at / 3) * 100 - (i / 3) * 86 - 10, 0.4, Math.Min(200, i * 14));
                fan.Children.Add(t);
            }
            Body.Children.Add(fan);
            if (files.Count > Max)
            {
                var more = Theme.Hover(new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(6, 4, 6, 5), Margin = new Thickness(-6, 4, -6, -4), Child = Text("Show all " + files.Count + " in Explorer  \u203A", 12, Theme.Primary, FontWeights.Normal) }, Brushes.Transparent);
                more.PreviewMouseLeftButtonDown += (s, e) => pressed = () => Catalog.Open(Folders[0]);
                Body.Children.Add(more);
            }
        }

        // A pile: the newest 2-3 files, slightly turned like a stack of prints, the kind and how many
        FrameworkElement Pile(string kind, List<FileSystemInfo> files)
        {
            var pile = new Grid { Width = 72, Height = 60, Margin = new Thickness(0, 4, 0, 4) };
            double[] turn = { 0, 7, -8 }, dx = { 0, 5, -5 }, dy = { 0, -3, -1 };
            for (int i = Math.Min(3, files.Count) - 1; i >= 0; i--)
            {
                FrameworkElement t = Thumb(files[i].FullName, kind == "Images", 46);
                var g = new TransformGroup();
                g.Children.Add(new RotateTransform(turn[i]));
                g.Children.Add(new TranslateTransform(dx[i], dy[i]));
                t.RenderTransform = g;
                t.RenderTransformOrigin = new Point(0.5, 0.5);
                pile.Children.Add(t);
            }
            var col = new StackPanel();
            col.Children.Add(pile);
            var name = Text(kind, 12, Theme.Primary, FontWeights.SemiBold);
            name.HorizontalAlignment = HorizontalAlignment.Center;
            col.Children.Add(name);
            var n = Text(files.Count + (files.Count == 1 ? " item" : " items"), 11, Theme.Secondary, FontWeights.Normal);
            n.HorizontalAlignment = HorizontalAlignment.Center;
            col.Children.Add(n);
            var b = Theme.Hover(new Border { CornerRadius = new CornerRadius(10), Padding = new Thickness(2, 2, 2, 6), Child = col, Cursor = Cursors.Hand }, Brushes.Transparent);
            b.PreviewMouseLeftButtonDown += (s, e) => pressed = () => Expand(kind);
            return b;
        }

        // A file in a fanned-out pile: click opens, drag drags it out (as you), right-click for more
        FrameworkElement Tile(FileSystemInfo f, bool image)
        {
            string path = f.FullName;
            var col = new StackPanel();
            var thumb = Thumb(path, image, 40);
            thumb.Margin = new Thickness(0, 4, 0, 4);
            col.Children.Add(thumb);
            col.Children.Add(new TextBlock { Text = f.Name, FontFamily = Theme.Text, FontSize = 11, Foreground = Theme.Primary, TextAlignment = TextAlignment.Center, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, MaxHeight = 30, Margin = new Thickness(2, 0, 2, 2) });
            var tile = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(0, 2, 0, 4), Child = col, ToolTip = f.Name }, Brushes.Transparent);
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

        // The shell icon; pictures get a small decoded preview in a white print frame (decoded off the UI thread)
        static FrameworkElement Thumb(string path, bool image, double size)
        {
            var img = new Image { Width = size, Height = size, Source = Icons.Get(path, (int)(size * 2)), Stretch = Stretch.Uniform };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
            if (!image) return img;
            img.Width = size - 4; img.Height = size * 0.75 - 4;
            img.Stretch = Stretch.UniformToFill;
            Preview(img, path);
            return new Border { Width = size, Height = size * 0.75, Background = Print, BorderBrush = Edge, BorderThickness = new Thickness(0.5), Padding = new Thickness(1.5), Child = img, ClipToBounds = true };
        }

        static readonly Brush Print = Freeze(new SolidColorBrush(Color.FromRgb(246, 246, 246))), Edge = Freeze(new SolidColorBrush(Color.FromArgb(60, 0, 0, 0)));
        static Brush Freeze(Brush b) { b.Freeze(); return b; }
        static readonly Dictionary<string, ImageSource> previews = new Dictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase);

        static void Preview(Image img, string path)
        {
            string key;
            try
            {
                if (((int)File.GetAttributes(path) & (0x1000 | 0x400000)) != 0) return; // offline / recall-on-access (OneDrive online-only): reading it downloads it
                key = path + "|" + File.GetLastWriteTimeUtc(path).Ticks;
            }
            catch { return; }
            ImageSource done;
            if (previews.TryGetValue(key, out done)) { if (done != null) img.Source = done; return; }
            ThreadPool.QueueUserWorkItem(_ =>
            {
                ImageSource b = null;
                try
                {
                    if (new FileInfo(path).Length < 40 * 1024 * 1024)
                        using (var s = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                        {
                            var bmp = new BitmapImage();
                            bmp.BeginInit();
                            bmp.CacheOption = BitmapCacheOption.OnLoad;
                            bmp.DecodePixelWidth = 128;
                            bmp.StreamSource = s;
                            bmp.EndInit();
                            bmp.Freeze();
                            b = bmp;
                        }
                }
                catch { } // not decodable (no codec, still being written): the icon stays
                img.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (previews.Count > 200) previews.Clear();
                    previews[key] = b;
                    if (b != null) img.Source = b;
                }));
            });
        }

        // Scale + slide + fade in, after delay ms; 30 fps (each frame redraws the whole see-through widget), held at the end
        static void Pop(UIElement e, double dx, double dy, double scale, int delay)
        {
            var s = new ScaleTransform(scale, scale);
            var t = new TranslateTransform(dx, dy);
            var g = new TransformGroup();
            g.Children.Add(s); g.Children.Add(t);
            e.RenderTransform = g;
            e.RenderTransformOrigin = new Point(0.5, 0.5);
            e.Opacity = 0;
            var begin = TimeSpan.FromMilliseconds(delay);
            Anim(t, TranslateTransform.XProperty, dx, 400, begin, true);
            Anim(t, TranslateTransform.YProperty, dy, 400, begin, true);
            Anim(s, ScaleTransform.ScaleXProperty, scale, 400, begin, true);
            Anim(s, ScaleTransform.ScaleYProperty, scale, 400, begin, true);
            Anim(e, UIElement.OpacityProperty, 0, 160, begin, false);
        }

        static void Anim(IAnimatable o, DependencyProperty p, double from, int ms, TimeSpan begin, bool spring)
        {
            double to = p == TranslateTransform.XProperty || p == TranslateTransform.YProperty ? 0 : 1;
            var a = new DoubleAnimation(from, to, TimeSpan.FromMilliseconds(ms)) { BeginTime = begin, EasingFunction = spring ? new Spring() : null };
            Timeline.SetDesiredFrameRate(a, 30);
            o.BeginAnimation(p, a);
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
