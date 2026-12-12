// Quick Look: Space on a file shows it large in a glass panel in the middle of the screen. The header has the name, the size
// and "3 of 12"; Open with / Markup / Rotate / Share sit on the right; the arrows on the sides (or the host's own arrow keys,
// see Go/Step) move to the next file in the same folder or selection. Pictures are decoded on a pool thread (down to 3000 px,
// EXIF turn applied); anything else shows Windows' own thumbnail (read off the UI thread) over its icon; video and audio play
// in place with a scrubber. Rotate only turns the picture on screen: "Save" writes it, "Cancel" puts it back. It opens
// growing from where the file is (when the host knows) and closes back toward it. It never takes the keyboard: the host
// (the Downloads stack, Spotlight) keeps it.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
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
    public class QuickLook : GlassWindow
    {
        static QuickLook current;
        const int HeaderH = 66, ControlsH = 52;
        static readonly string[] ImageExt = { ".png", ".jpg", ".jpeg", ".jpe", ".bmp", ".gif", ".tif", ".tiff", ".ico" };
        static readonly string[] TurnExt = { ".png", ".jpg", ".jpeg", ".jpe", ".bmp", ".tif", ".tiff" }; // (a gif would lose its frames)
        static readonly string[] MediaExt = { ".mp4", ".m4v", ".mov", ".mkv", ".avi", ".wmv", ".webm", ".mp3", ".wav", ".flac", ".m4a", ".aac", ".ogg", ".wma" };
        static readonly string[] AudioExt = { ".mp3", ".wav", ".flac", ".m4a", ".aac", ".ogg", ".wma" };

        bool closing;
        List<string> files;
        int index, gen;
        string path;
        double turn;            // degrees the picture is turned on screen (not saved yet)
        int pixW, pixH;         // the picture on screen
        double curH;            // the height of the box it was sized to
        BitmapSource shown;     // the real picture (not the icon) when there is one
        readonly double boxW, boxH;
        TextBlock nameText, subText;
        Image pic;
        MediaElement media;
        Border mediaBar, savePill, rotateBtn, markupBtn, prev, next, scrubFill, playBtn;
        TextBlock timeText, playGlyph;
        ScaleTransform scrubScale = new ScaleTransform(0, 1);
        RotateTransform rot = new RotateTransform();
        ScaleTransform fit = new ScaleTransform(1, 1);
        DispatcherTimer tick;
        bool playing, scrubbing;
        double trackW;

        public static bool Open { get { return current != null && !current.closing; } }

        // siblings: the files to step through (null: the folder the file is in). from: the file's place on screen (WPF units), if known
        public static void Toggle(string path, IList<string> siblings, Rect? from)
        {
            if (Open) { Dismiss(); return; }
            current = new QuickLook(path, siblings, from);
            current.Show();
        }

        public static void Dismiss()
        {
            QuickLook q = current;
            if (q == null || q.closing) return;
            q.closing = true;
            current = null;
            q.StopMedia();
            q.SpringOut(0.94, q.Close);
        }

        // The host's selection moved: show that file here (no close and reopen)
        public static void Go(string path)
        {
            QuickLook q = current;
            if (q == null || q.closing) return;
            int i = q.files.FindIndex(f => string.Equals(f, path, StringComparison.OrdinalIgnoreCase));
            if (i < 0) { q.files = Folder(path); i = Math.Max(0, q.files.FindIndex(f => string.Equals(f, path, StringComparison.OrdinalIgnoreCase))); }
            q.Load(i);
        }

        public static void Step(int d)
        {
            QuickLook q = current;
            if (q == null || q.closing || q.files.Count < 2) return;
            q.Load(((q.index + d) % q.files.Count + q.files.Count) % q.files.Count);
        }

        // ------------------------------------------------------------------ pieces (also checked by Check)

        public static string KindOf(string p)
        {
            string x = Path.GetExtension(p).ToLowerInvariant();
            return ImageExt.Contains(x) ? "image" : MediaExt.Contains(x) ? "media" : "other";
        }

        // (exception messages carry file paths: only the kind goes in the log)
        static string Why(Exception e) { return "quick look: " + e.GetType().Name; }

        public static string Counter(int i, int n) { return (i + 1) + " of " + n; }

        public static string Size(long b)
        {
            if (b < 1024) return b + " bytes";
            double v = b / 1024.0; string[] u = { "KB", "MB", "GB", "TB" }; int k = 0;
            while (v >= 1024 && k < u.Length - 1) { v /= 1024; k++; }
            return (v >= 100 ? v.ToString("0") : v.ToString("0.#")) + " " + u[k];
        }

        public static string Clock(double sec)
        {
            if (double.IsNaN(sec) || sec < 0) sec = 0;
            var t = TimeSpan.FromSeconds(Math.Floor(sec));
            return t.TotalHours >= 1 ? string.Format("{0}:{1:00}:{2:00}", (int)t.TotalHours, t.Minutes, t.Seconds) : string.Format("{0}:{1:00}", t.Minutes, t.Seconds);
        }

        public static int Rotation(int exif) { return exif == 3 ? 180 : exif == 6 ? 90 : exif == 8 ? 270 : 0; }

        // The scale that makes a w x h picture turned by `quarters` quarter-turns fit a box (never past 3x)
        public static double Fit(double bw, double bh, double w, double h, int quarters)
        {
            if (w <= 0 || h <= 0) return 1;
            double s = (quarters & 1) == 1 ? Math.Min(bw / h, bh / w) : Math.Min(bw / w, bh / h);
            return Math.Min(s, 3);
        }

        static List<string> Folder(string path)
        {
            try
            {
                string dir = Path.GetDirectoryName(path);
                var list = new List<string>();
                foreach (string f in Directory.EnumerateFiles(dir))
                {
                    var a = File.GetAttributes(f);
                    if ((a & (FileAttributes.Hidden | FileAttributes.System)) == 0) list.Add(f);
                    if (list.Count >= 500) break;
                }
                list.Sort(StringComparer.OrdinalIgnoreCase);
                if (!list.Any(f => string.Equals(f, path, StringComparison.OrdinalIgnoreCase))) list.Add(path);
                return list;
            }
            catch { return new List<string> { path }; }
        }

        // ------------------------------------------------------------------ window

        QuickLook(string first, IList<string> siblings, Rect? from)
        {
            NoActivate = true;
            ShowActivated = false;
            Topmost = true;
            GpuSeeThrough = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 18;
            MotionArea = "menus";
            double w = Math.Min(900, SystemParameters.PrimaryScreenWidth * 0.72), h = Math.Min(680, SystemParameters.PrimaryScreenHeight * 0.78);
            boxW = w - 40; boxH = h - HeaderH - 18;
            trackW = w - 230;
            files = siblings != null && siblings.Count > 0 ? new List<string>(siblings) : Folder(first);
            if (!files.Any(f => string.Equals(f, first, StringComparison.OrdinalIgnoreCase))) files.Add(first);

            nameText = Dropdown.Text("", 14, Theme.Primary, true);
            subText = Dropdown.Text("", 12, Theme.Secondary, false);
            var title = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(18, 0, 8, 0) };
            title.Children.Add(nameText);
            title.Children.Add(subText);

            rotateBtn = Tool("\uE7AD", "Rotate", Rotate);
            markupBtn = Tool("\uE70F", "Markup", Markup);
            savePill = new Border { Visibility = Visibility.Collapsed, Margin = new Thickness(0, 0, 6, 0) };
            var tools = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0) };
            tools.Children.Add(savePill);
            tools.Children.Add(Tool("\uE8A7", "Open with", () => Native.RunAsUser("rundll32.exe", "shell32.dll,OpenAs_RunDLL " + Native.Quote(path))));
            tools.Children.Add(markupBtn);
            tools.Children.Add(rotateBtn);
            tools.Children.Add(Tool("\uE72D", "Share", Share));
            var head = new Grid { Height = HeaderH };
            head.ColumnDefinitions.Add(new ColumnDefinition());
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.Children.Add(title);
            Grid.SetColumn(tools, 1);
            head.Children.Add(tools);
            DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);

            pic = new Image { Stretch = Stretch.Fill, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5) };
            var group = new TransformGroup();
            group.Children.Add(rot);
            group.Children.Add(fit);
            pic.RenderTransform = group;
            RenderOptions.SetBitmapScalingMode(pic, BitmapScalingMode.HighQuality);
            media = new MediaElement { LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Manual, Stretch = Stretch.Uniform, Visibility = Visibility.Collapsed, Margin = new Thickness(20, 0, 20, 0) };
            media.MediaOpened += (s, e) => { if (closing) return; media.Play(); SetPlaying(true); };
            media.MediaEnded += (s, e) => { media.Position = TimeSpan.Zero; media.Pause(); SetPlaying(false); Refresh(); };
            media.MediaFailed += (s, e) => { mediaBar.Visibility = Visibility.Collapsed; media.Visibility = Visibility.Collapsed; };
            media.MouseLeftButtonUp += (s, e) => TogglePlay();
            prev = Arrow("\uE76B", HorizontalAlignment.Left, -1);
            next = Arrow("\uE76C", HorizontalAlignment.Right, 1);
            var stage = new Grid { ClipToBounds = true };
            stage.Children.Add(pic);
            stage.Children.Add(media);
            stage.Children.Add(prev);
            stage.Children.Add(next);

            mediaBar = MakeBar(w);
            DockPanel.SetDock(mediaBar, System.Windows.Controls.Dock.Bottom);
            var dp = new DockPanel { Width = w, Height = h };
            dp.Children.Add(head);
            dp.Children.Add(mediaBar);
            dp.Children.Add(stage);
            Root.Children.Add(dp);
            GlassWidth = w;
            Root.Height = h;
            Height = h + 2 * Shadow;
            Left = (SystemParameters.PrimaryScreenWidth - w) / 2 - Shadow;
            Top = (SystemParameters.PrimaryScreenHeight - h) / 2 - Shadow;
            if (from.HasValue) // (grows from where the file is, and goes back toward it)
            {
                Point c = new Point(from.Value.Left + from.Value.Width / 2, from.Value.Top + from.Value.Height / 2);
                GrowFrom = new Point(Math.Max(0, Math.Min(1, (c.X - Left - Shadow) / w)), Math.Max(0, Math.Min(1, (c.Y - Top - Shadow) / h)));
            }
            tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            tick.Tick += (s, e) => Refresh();
            Closed += (s, e) => { StopMedia(); if (current == this) current = null; };
            Loaded += (s, e) => SpringIn(0.92);
            Load(files.FindIndex(f => string.Equals(f, first, StringComparison.OrdinalIgnoreCase)));
        }

        Border Tool(string glyph, string label, Action act)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(Dropdown.Glyph(glyph, 14, Theme.Primary));
            var t = Dropdown.Text(label, 12.5, Theme.Primary, false);
            t.Margin = new Thickness(6, 0, 0, 1);
            row.Children.Add(t);
            var b = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(10, 6, 10, 6), Margin = new Thickness(2, 0, 0, 0), Child = row, Cursor = Cursors.Hand }, Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { act(); } catch (Exception x) { Log.Write(Why(x)); } };
            return b;
        }

        Border Arrow(string glyph, HorizontalAlignment side, int d)
        {
            var b = Theme.Hover(new Border { Width = 34, Height = 34, CornerRadius = new CornerRadius(17), Margin = new Thickness(8, 0, 8, 0), HorizontalAlignment = side, VerticalAlignment = VerticalAlignment.Center,
                                              Child = Dropdown.Glyph(glyph, 14, Theme.Primary), Cursor = Cursors.Hand }, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; Step(d); };
            return b;
        }

        // ------------------------------------------------------------------ showing a file

        void Load(int i)
        {
            if (i < 0 || i >= files.Count) return;
            index = i;
            path = files[i];
            int my = ++gen;
            StopMedia();
            ResetTurn();
            nameText.Text = Path.GetFileName(path);
            long len = 0;
            try { len = new FileInfo(path).Length; } catch { }
            subText.Text = Size(len) + (files.Count > 1 ? "  ·  " + Counter(index, files.Count) : "");
            prev.Visibility = next.Visibility = files.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
            string kind = KindOf(path);
            bool turnable = kind == "image" && TurnExt.Contains(Path.GetExtension(path).ToLowerInvariant());
            rotateBtn.Visibility = turnable ? Visibility.Visible : Visibility.Collapsed;
            markupBtn.Visibility = kind == "image" ? Visibility.Visible : Visibility.Collapsed;
            mediaBar.Visibility = kind == "media" ? Visibility.Visible : Visibility.Collapsed;
            media.Visibility = Visibility.Collapsed;
            double bh = kind == "media" ? boxH - ControlsH : boxH;
            Picture(null, 256, 256, bh, 1);
            shown = null;
            string p = path;
            IconWorker.Get(p, 256, ic => { if (my == gen && !closing && pic.Source == null && ic != null) pic.Source = ic; });
            if (kind == "image")
            {
                ThreadPool.QueueUserWorkItem(o =>
                {
                    if (my != gen || closing) return; // (holding an arrow queues a step each: only the last is decoded)
                    BitmapSource bs = null;
                    try { bs = Decode(p, 2400); } catch (Exception e) { Log.Write(Why(e)); }
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (my != gen || closing) return;
                        if (bs != null) Picture(bs, bs.PixelWidth, bs.PixelHeight, boxH, 3);
                        else Thumbs.Get(p, 1024, big => { if (big != null && my == gen && !closing) Picture(big, big.Width, big.Height, boxH, 3); });
                    }), DispatcherPriority.Background);
                });
            }
            else
            {
                Thumbs.Get(p, 1024, big => { if (big != null && my == gen && !closing) Picture(big, big.Width, big.Height, bh, 3); });
                if (kind == "media") StartMedia(p);
            }
        }

        // Size the picture to the box once (Width/Height), so the turn and any later change are only transforms
        void Picture(ImageSource src, double w, double h, double bh, double max)
        {
            double s = Math.Min(Math.Min(boxW / w, bh / h), max);
            pixW = (int)w; pixH = (int)h; curH = bh;
            pic.Source = src;
            pic.Width = Math.Max(1, w * s);
            pic.Height = Math.Max(1, h * s);
            shown = src as BitmapSource;
            ApplyTurn(false);
        }

        static BitmapSource Decode(string p, int maxPx)
        {
            int pw, ph, deg;
            using (var fs = new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            {
                BitmapFrame f = BitmapDecoder.Create(fs, BitmapCreateOptions.DelayCreation, BitmapCacheOption.None).Frames[0];
                pw = f.PixelWidth; ph = f.PixelHeight; deg = ExifDegrees(f);
            }
            var bi = new BitmapImage();
            using (var fs = new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            {
                bi.BeginInit();
                bi.CacheOption = BitmapCacheOption.OnLoad;
                bi.StreamSource = fs;
                if (Math.Max(pw, ph) > maxPx) { if (pw >= ph) bi.DecodePixelWidth = maxPx; else bi.DecodePixelHeight = maxPx; }
                bi.EndInit();
            }
            bi.Freeze();
            if (deg == 0) return bi;
            var t = new TransformedBitmap(bi, new RotateTransform(deg));
            t.Freeze();
            return t;
        }

        static int ExifDegrees(BitmapFrame f)
        {
            try
            {
                var m = f.Metadata as BitmapMetadata;
                object o = m == null ? null : m.GetQuery("/app1/ifd/{ushort=274}");
                return o is ushort ? Rotation((ushort)o) : 0;
            }
            catch { return 0; }
        }

        // ------------------------------------------------------------------ rotate (on screen; Save writes it)

        void Rotate()
        {
            if (shown == null || pic.Width <= 0) return;
            turn = Math.Round(turn / 90) * 90 + 90;
            ApplyTurn(true);
            Border save = Pill("Save", true, SaveTurn), cancel = Pill("Cancel", false, () => { turn = Math.Round(turn / 360) * 360; ApplyTurn(true); });
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(cancel);
            row.Children.Add(save);
            savePill.Child = row;
            savePill.Visibility = Quarter() == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        int Quarter() { return (int)(((Math.Round(turn / 90) % 4) + 4) % 4); }

        void ApplyTurn(bool animate)
        {
            if (pic.Width <= 0 || pixW <= 0) return;
            int q = Quarter();
            double rel = Fit(boxW, curH, pixW, pixH, q) / Math.Max(0.0001, Fit(boxW, curH, pixW, pixH, 0));
            if (q == 0) rel = 1;
            if (!animate || !Motion.On("menus"))
            {
                rot.BeginAnimation(RotateTransform.AngleProperty, null); rot.Angle = turn;
                fit.BeginAnimation(ScaleTransform.ScaleXProperty, null); fit.BeginAnimation(ScaleTransform.ScaleYProperty, null);
                fit.ScaleX = fit.ScaleY = rel;
                return;
            }
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var ms = TimeSpan.FromMilliseconds(220);
            rot.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(turn, ms) { EasingFunction = ease });
            var sc = new DoubleAnimation(rel, ms) { EasingFunction = ease };
            fit.BeginAnimation(ScaleTransform.ScaleXProperty, sc);
            fit.BeginAnimation(ScaleTransform.ScaleYProperty, sc);
        }

        void ResetTurn()
        {
            turn = 0;
            savePill.Visibility = Visibility.Collapsed;
            rot.BeginAnimation(RotateTransform.AngleProperty, null); rot.Angle = 0;
            fit.BeginAnimation(ScaleTransform.ScaleXProperty, null); fit.BeginAnimation(ScaleTransform.ScaleYProperty, null);
            fit.ScaleX = fit.ScaleY = 1;
        }

        Border Pill(string text, bool main, Action act)
        {
            var b = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(10, 5, 10, 6), Margin = new Thickness(2, 0, 0, 0), Cursor = Cursors.Hand,
                                             Child = Dropdown.Text(text, 12.5, Theme.Primary, main) }, main ? Theme.Fill : Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; act(); };
            return b;
        }

        void SaveTurn()
        {
            int q = Quarter();
            string p = path;
            if (q == 0) return;
            savePill.Visibility = Visibility.Collapsed;
            ThreadPool.QueueUserWorkItem(o =>
            {
                string err = SaveTurned(p, q);
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (err != null) Banner.Pop(new Note { App = "Quick Look", Title = "Quick Look", Body = err, When = DateTime.Now });
                    if (!closing && string.Equals(path, p, StringComparison.OrdinalIgnoreCase)) Load(index);
                }));
            });
        }

        // shortcut: the saved copy has no metadata (EXIF, colour profile are dropped), upgrade if photos matter
        // The new copy is written beside the picture and swapped in with a backup kept until the swap worked; if anything fails
        // the original (or the finished copy, when the swap took the original away) is put back.
        static string SaveTurned(string p, int quarters)
        {
            string tmp = p + ".glass-tmp", bak = p + ".glass-bak";
            try
            {
                BitmapDecoder dec;
                using (var fs = new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                    dec = BitmapDecoder.Create(fs, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad);
                if (dec.Frames.Count > 1) return "Can't rotate a multi-page file"; // (only the first page would be kept)
                BitmapFrame f = dec.Frames[0];
                var t = new TransformedBitmap(f, new RotateTransform((ExifDegrees(f) + quarters * 90) % 360));
                BitmapEncoder enc;
                switch (Path.GetExtension(p).ToLowerInvariant())
                {
                    case ".png": enc = new PngBitmapEncoder(); break;
                    case ".bmp": enc = new BmpBitmapEncoder(); break;
                    case ".tif": case ".tiff": enc = new TiffBitmapEncoder(); break;
                    default: enc = new JpegBitmapEncoder { QualityLevel = 95 }; break;
                }
                enc.Frames.Add(BitmapFrame.Create(t));
                using (var o = new FileStream(tmp, FileMode.Create, FileAccess.Write)) enc.Save(o);
                File.Replace(tmp, p, bak, true);
                try { File.Delete(bak); } catch { }
                return null;
            }
            catch (Exception e)
            {
                Log.Write(Why(e));
                try
                {
                    if (!File.Exists(p))
                    {
                        if (File.Exists(bak)) File.Move(bak, p);        // the swap moved the original away and then failed: put it back
                        else if (File.Exists(tmp)) { File.Move(tmp, p); return "Couldn't save the rotated picture"; } // (nothing else is left: the finished copy beats none)
                    }
                    if (File.Exists(tmp)) File.Delete(tmp);
                }
                catch (Exception e2) { Log.Write(Why(e2)); }
                return "Couldn't save the rotated picture";
            }
        }

        // ------------------------------------------------------------------ markup / share

        void Markup()
        {
            if (ShareX.Installed) { Native.RunAsUser(ShareX.Exe, ShareX.EditorArgs(path)); return; }
            // shortcut: Windows' Snipping Tool opens through its protocol; an old Windows without it just does nothing
            Catalog.Open("ms-screensketch:edit?source=" + Uri.EscapeDataString(path) + "&isTemporary=false&sharingEnabled=true");
        }

        [ComImport, Guid("3A3DCD6C-3EAB-43DC-BCDE-45671CE800C8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IDataTransferManagerInterop
        {
            IntPtr GetForWindow(IntPtr appWindow, [In] ref Guid riid);
            void ShowShareUIForWindow(IntPtr appWindow);
        }

        static readonly Guid DataTransferManagerId = new Guid("a5caee9b-8708-49d1-8d36-67d25a8da00c");

        void Share()
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            string p = path;
            Action fallback = () => Search.Reveal(new Hit { File = p }); // (no share sheet here: show the file in Explorer)
            try
            {
                var factory = (IDataTransferManagerInterop)WindowsRuntimeMarshal.GetActivationFactory(typeof(global::Windows.ApplicationModel.DataTransfer.DataTransferManager));
                Guid iid = DataTransferManagerId;
                IntPtr unk = factory.GetForWindow(hwnd, ref iid);
                var dtm = (global::Windows.ApplicationModel.DataTransfer.DataTransferManager)Marshal.GetObjectForIUnknown(unk);
                Marshal.Release(unk);
                WinRt.Then(global::Windows.Storage.StorageFile.GetFileFromPathAsync(p), file =>
                {
                    global::Windows.Foundation.TypedEventHandler<global::Windows.ApplicationModel.DataTransfer.DataTransferManager, global::Windows.ApplicationModel.DataTransfer.DataRequestedEventArgs> handler = null;
                    handler = (m, a) =>
                    {
                        dtm.DataRequested -= handler;
                        a.Request.Data.Properties.Title = Path.GetFileName(p);
                        a.Request.Data.SetStorageItems(new global::Windows.Storage.IStorageItem[] { file });
                    };
                    dtm.DataRequested += handler;
                    Native.TakeForeground(hwnd); // (the share sheet only opens for the window in front; Quick Look never takes focus on its own)
                    try { factory.ShowShareUIForWindow(hwnd); } catch (Exception e) { Log.Write(Why(e)); dtm.DataRequested -= handler; fallback(); }
                }, fallback);
            }
            catch (Exception e) { Log.Write(Why(e)); fallback(); }
        }

        // ------------------------------------------------------------------ video and audio

        Border MakeBar(double w)
        {
            playGlyph = Dropdown.Glyph("\uE769", 15, Theme.Primary);
            playBtn = Theme.Hover(new Border { Width = 34, Height = 34, CornerRadius = new CornerRadius(17), Child = playGlyph, Cursor = Cursors.Hand }, Brushes.Transparent);
            playBtn.MouseLeftButtonUp += (s, e) => { e.Handled = true; TogglePlay(); };
            var track = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.Fill, VerticalAlignment = VerticalAlignment.Center, Width = trackW, IsHitTestVisible = false };
            scrubFill = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.Primary, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left,
                                     Width = trackW, RenderTransformOrigin = new Point(0, 0.5), RenderTransform = scrubScale, IsHitTestVisible = false };
            var scrub = new Grid { Width = trackW, Height = 24, Background = Brushes.Transparent, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
            scrub.Children.Add(track);
            scrub.Children.Add(scrubFill);
            Action<MouseEventArgs> seek = e =>
            {
                if (!media.NaturalDuration.HasTimeSpan) return;
                double f = Math.Max(0, Math.Min(1, e.GetPosition(scrub).X / trackW));
                media.Position = TimeSpan.FromSeconds(media.NaturalDuration.TimeSpan.TotalSeconds * f);
                scrubScale.ScaleX = f;
                Refresh();
            };
            scrub.MouseLeftButtonDown += (s, e) => { scrubbing = true; scrub.CaptureMouse(); seek(e); e.Handled = true; };
            scrub.MouseMove += (s, e) => { if (scrubbing) seek(e); };
            scrub.MouseLeftButtonUp += (s, e) => { scrubbing = false; scrub.ReleaseMouseCapture(); e.Handled = true; };
            timeText = Dropdown.Text("0:00 / 0:00", 12, Theme.Secondary, false);
            timeText.Margin = new Thickness(12, 0, 0, 0);
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Height = ControlsH };
            playBtn.VerticalAlignment = VerticalAlignment.Center;
            playBtn.Margin = new Thickness(0, 0, 10, 0);
            timeText.VerticalAlignment = VerticalAlignment.Center;
            row.Children.Add(playBtn);
            row.Children.Add(scrub);
            row.Children.Add(timeText);
            return new Border { Child = row, Visibility = Visibility.Collapsed, Height = ControlsH };
        }

        void StartMedia(string p)
        {
            bool audio = AudioExt.Contains(Path.GetExtension(p).ToLowerInvariant());
            scrubScale.ScaleX = 0;
            timeText.Text = "0:00 / 0:00";
            media.Visibility = audio ? Visibility.Hidden : Visibility.Visible; // (hidden still plays; the icon or cover stays on screen)
            try { media.Source = new Uri(p); tick.Start(); }
            catch (Exception e) { Log.Write(Why(e)); mediaBar.Visibility = Visibility.Collapsed; }
        }

        void StopMedia()
        {
            if (tick != null) tick.Stop();
            playing = false;
            try { media.Stop(); media.Close(); media.Source = null; } catch { }
        }

        void SetPlaying(bool on) { playing = on; playGlyph.Text = on ? "\uE769" : "\uE768"; }

        void TogglePlay()
        {
            if (media.Source == null) return;
            if (playing) { media.Pause(); SetPlaying(false); } else { media.Play(); SetPlaying(true); }
        }

        void Refresh()
        {
            if (media.Source == null || !media.NaturalDuration.HasTimeSpan) return;
            double total = media.NaturalDuration.TimeSpan.TotalSeconds, at = media.Position.TotalSeconds;
            if (!scrubbing) scrubScale.ScaleX = total <= 0 ? 0 : Math.Min(1, at / total);
            timeText.Text = Clock(at) + " / " + Clock(total);
        }

        // ------------------------------------------------------------------ self-check

        public static string Check()
        {
            var bad = new List<string>();
            if (KindOf(@"C:\a\photo.JPG") != "image" || KindOf("x.mkv") != "media" || KindOf("x.docx") != "other" || KindOf("noext") != "other") bad.Add("kinds");
            if (Counter(2, 12) != "3 of 12") bad.Add("counter");
            if (Size(512) != "512 bytes" || Size(1536) != "1.5 KB" || Size(5 * 1024 * 1024) != "5 MB" || Size(250L * 1024 * 1024) != "250 MB") bad.Add("size " + Size(1536) + "/" + Size(5 * 1024 * 1024));
            if (Clock(5) != "0:05" || Clock(125) != "2:05" || Clock(3725) != "1:02:05" || Clock(double.NaN) != "0:00") bad.Add("clock");
            if (Rotation(1) != 0 || Rotation(6) != 90 || Rotation(3) != 180 || Rotation(8) != 270) bad.Add("exif");
            if (Math.Abs(Fit(800, 600, 400, 300, 0) - 2) > 1e-9 || Math.Abs(Fit(800, 600, 4000, 3000, 0) - 0.2) > 1e-9) bad.Add("fit");
            if (Math.Abs(Fit(800, 600, 1000, 500, 1) - 0.6) > 1e-9) bad.Add("fit turned");
            if (Fit(800, 600, 10, 10, 0) != 3) bad.Add("fit cap");
            // a real file through the picture path: a 3x2 png comes back 3x2; turned twice and saved it is still 3x2; once, 2x3
            string dir = Path.Combine(Path.GetTempPath(), "glass-ql-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(dir);
                string png = Path.Combine(dir, "a.png");
                var src = BitmapSource.Create(3, 2, 96, 96, PixelFormats.Bgr32, null, new byte[3 * 2 * 4], 12);
                var enc = new PngBitmapEncoder();
                enc.Frames.Add(BitmapFrame.Create(src));
                using (var f = File.Create(png)) enc.Save(f);
                BitmapSource d = Decode(png, 3000);
                if (d.PixelWidth != 3 || d.PixelHeight != 2) bad.Add("decode");
                if (Decode(png, 2).PixelWidth > 2) bad.Add("decode small");
                if (SaveTurned(png, 1) != null || Decode(png, 3000).PixelWidth != 2) bad.Add("save turned once");
                if (SaveTurned(png, 2) != null || Decode(png, 3000).PixelWidth != 2) bad.Add("save turned twice");
                if (Folder(png).Count != 1) bad.Add("folder");
                // a save that fails leaves the picture exactly as it was, with no leftovers; a two-page tiff is refused
                byte[] orig = File.ReadAllBytes(png);
                using (var hold = new FileStream(png, FileMode.Open, FileAccess.Read, FileShare.Read))
                    if (SaveTurned(png, 1) == null) bad.Add("locked save said yes");
                if (!File.ReadAllBytes(png).SequenceEqual(orig) || File.Exists(png + ".glass-tmp") || File.Exists(png + ".glass-bak")) bad.Add("locked save changed things");
                string tif = Path.Combine(dir, "m.tif");
                var te = new TiffBitmapEncoder();
                te.Frames.Add(BitmapFrame.Create(src)); te.Frames.Add(BitmapFrame.Create(src));
                using (var f = File.Create(tif)) te.Save(f);
                byte[] tifBytes = File.ReadAllBytes(tif);
                if (SaveTurned(tif, 1) != "Can't rotate a multi-page file" || !File.ReadAllBytes(tif).SequenceEqual(tifBytes)) bad.Add("multi-page tiff");
            }
            catch (Exception e) { bad.Add(e.Message); }
            finally { try { Directory.Delete(dir, true); } catch { } }
            return bad.Count == 0 ? "PASS quick look: file kinds, size and time text, EXIF turn, fit, picture decode, save turned, a failed save keeps the picture, multi-page tiff refused" : "FAIL quick look: " + string.Join("; ", bad);
        }
    }
}
