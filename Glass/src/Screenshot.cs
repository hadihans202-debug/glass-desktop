// macOS-style screenshot thumbnail: after a screenshot (Lightshot, Win+Shift+S / Snipping Tool, PrtSc, Win+PrtSc) a small
// glass card with the picture slides in at the bottom right above the dock for ~6 s (stays while the mouse is on it).
// Drag it into any app to drop the image file, click it to mark it up in Snipping Tool, swipe it right or press x to dismiss.
// Seen two ways, both event-driven (no polling): the clipboard (WM_CLIPBOARDUPDATE, only when a screenshot tool put the
// image there) and new files in the Screenshots folder (and Lightshot's save folder).
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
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
    public static class Screenshot
    {
        [DllImport("user32.dll")] static extern bool AddClipboardFormatListener(IntPtr h);
        [DllImport("user32.dll")] static extern IntPtr GetClipboardOwner();

        static readonly string[] Tools = { "lightshot.exe", "snippingtool.exe", "screenclippinghost.exe", "screensketch.exe", "sharex.exe" };
        static readonly HashSet<string> ours = new HashSet<string>(StringComparer.OrdinalIgnoreCase); // files Glass saved itself
        static readonly List<FileSystemWatcher> watchers = new List<FileSystemWatcher>();
        static HwndSource listener;
        static Dispatcher ui;
        static ShotThumb current;
        static DateTime shownAt;
        const double MergeSeconds = 3; // the clipboard copy and the saved file of one screenshot arrive within this

        public static void Start()
        {
            try
            {
                ui = Dispatcher.CurrentDispatcher;
                // A message-only window (parent HWND_MESSAGE) that Windows tells about every clipboard change
                listener = new HwndSource(new HwndSourceParameters("GlassScreenshots") { ParentWindow = new IntPtr(-3), WindowStyle = 0 });
                listener.AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
                {
                    if (msg == 0x031D) ui.BeginInvoke(new Action(() => OnClipboard(3)), DispatcherPriority.Background); // WM_CLIPBOARDUPDATE
                    return IntPtr.Zero;
                });
                AddClipboardFormatListener(listener.Handle);
                string shots = Folder();
                Directory.CreateDirectory(shots);
                Watch(shots, false);
                // shortcut: Lightshot's folder is read once at start; a folder changed later is seen after Glass restarts
                string light = Microsoft.Win32.Registry.GetValue(@"HKEY_CURRENT_USER\Software\SkillBrains\Lightshot", "LastSavedDir", null) as string;
                if (!string.IsNullOrEmpty(light) && Directory.Exists(light) && !string.Equals(Path.GetFullPath(light).TrimEnd('\\'), Path.GetFullPath(shots).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
                    Watch(light, true);
                Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND && current != null && Glass.Focus.GameHold() != null) current.Dismiss(); };
                Hotkeys.Set(47, Settings.On("key_shot", true), 0x6, 0x35, () => { if (Glass.Focus.GameHold() == null) ShotBar.Toggle(); }); // Ctrl+Shift+5: the capture toolbar (macOS: Shift+Cmd+5)
                string sx = ShareX.Installed ? ShareX.OutputFolder() : null; // (ShareX installed after Glass started: seen after the next start, like Lightshot's folder)
                ShareX.Warm(); // (to the tray, so the first capture is quick)
                if (sx != null) { Directory.CreateDirectory(sx); Watch(sx, false, true); } // (made here if ShareX has not saved anything yet: the watcher needs it)
                // The laptop's screenshot key is the plain F6 (Fn Lock off; a key probe saw vk 0x75), Lightshot's old key: ShareX's region
                // capture at once (Windows' Snipping Tool without ShareX). Fn+F6 sends Win+Shift+S, which Windows already answers.
                // A global F6: other apps no longer get it (key_f6=0 gives it back); while Lightshot holds it Hotkeys retries every 2 s
                // Let go of while a browser, Explorer or Office app is in front (their own F6: the address bar, the ribbon), taken back when you leave
                F6Sync(Native.GetForegroundWindow());
                Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) F6Sync(h); };
                ShareX.RecordingChanged += on => { if (!on) Later(1500, OnRecordingEnded); };
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Apps whose own F6 matters (address bar, ribbon): the plain F6 is not Glass's while one of them is in front
        static readonly string[] F6Apps = { "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "explorer", "winword", "excel", "powerpnt" };
        public static bool F6Free(string exe)
        {
            string n = string.IsNullOrEmpty(exe) ? null : Path.GetFileNameWithoutExtension(exe);
            return n == null || Array.IndexOf(F6Apps, n.ToLowerInvariant()) < 0;
        }

        static void F6Sync(IntPtr front)
        {
            Hotkeys.Set(49, Settings.On("key_f6", true) && F6Free(ExeOf(front)), 0, 0x75, () =>
            {
                if (Glass.Focus.GameHold() != null) return;
                if (!ShareX.Usable(ShotMode.Area) || !ShareX.Run(ShareX.Args(ShotMode.Area))) Catalog.Open("ms-screenclip:");
            });
        }

        // Pictures\Screenshots (FOLDERID_Screenshots; it can be moved)
        internal static string Folder()
        {
            string f = null;
            try { f = Native.KnownFolder(new Guid("b7bede81-df94-4682-a7d8-57a52620b86f")); } catch { }
            return string.IsNullOrEmpty(f) ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "Screenshots") : f;
        }

        static void Watch(string dir, bool lightshot, bool deep = false)
        {
            var w = new FileSystemWatcher(dir) { NotifyFilter = NotifyFilters.FileName, IncludeSubdirectories = deep }; // (deep: ShareX keeps a sub-folder per month)
            FileSystemEventHandler seen = (s, e) => { if (Counts(e.Name, lightshot)) ui.BeginInvoke(new Action(() => OnFile(e.FullPath, 6))); };
            w.Created += seen;
            w.Renamed += (s, e) => seen(s, e);
            w.EnableRaisingEvents = true;
            watchers.Add(w); // (kept referenced: a collected watcher stops raising)
        }

        // A new file in a watched folder is a screenshot: an image; in Lightshot's folder (often Downloads or the
        // Desktop) only Lightshot's own "Screenshot_N.png" names
        public static bool Counts(string name, bool lightshotFolder)
        {
            string ext = (Path.GetExtension(name ?? "") ?? "").ToLowerInvariant();
            if (ext != ".png" && ext != ".jpg" && ext != ".jpeg" && ext != ".bmp" && ext != ".gif") return false;
            return !lightshotFolder || Path.GetFileName(name).StartsWith("Screenshot", StringComparison.OrdinalIgnoreCase);
        }

        // ShareX's recordings: not a "new file" (it grows for minutes): seen once the recording has ended
        public static bool IsVideo(string name)
        {
            string ext = (Path.GetExtension(name ?? "") ?? "").ToLowerInvariant();
            return ext == ".mp4" || ext == ".webm" || ext == ".mkv";
        }

        static void OnRecordingEnded()
        {
            string dir = ShareX.OutputFolder();
            System.Threading.ThreadPool.QueueUserWorkItem(_ => // (the whole folder is walked: not on the UI thread)
            {
                try
                {
                    string best = null;
                    if (!Directory.Exists(dir)) return;
                    DateTime when = DateTime.MinValue;
                    foreach (string f in Directory.EnumerateFiles(dir, "*", SearchOption.AllDirectories))
                    {
                        if (!IsVideo(f)) continue;
                        DateTime w = File.GetLastWriteTimeUtc(f);
                        if (w > when) { when = w; best = f; }
                    }
                    if (best != null && (DateTime.UtcNow - when).TotalSeconds < 60) ui.BeginInvoke(new Action(() => OnFile(best, 6)));
                }
                catch (Exception e) { Log.Write("recording folder: " + e.GetType().Name); }
            });
        }

        // A video has no picture to show: a dark tile with a play button
        static BitmapSource VideoTile()
        {
            var dv = new DrawingVisual();
            using (DrawingContext c = dv.RenderOpen())
            {
                c.DrawRectangle(new LinearGradientBrush(Color.FromRgb(60, 64, 82), Color.FromRgb(26, 27, 34), 90), null, new Rect(0, 0, 400, 225));
                c.DrawEllipse(new SolidColorBrush(Color.FromArgb(230, 255, 255, 255)), null, new Point(200, 112), 40, 40);
                var tri = new StreamGeometry();
                using (StreamGeometryContext g = tri.Open()) { g.BeginFigure(new Point(188, 90), true, true); g.LineTo(new Point(188, 134), true, false); g.LineTo(new Point(222, 112), true, false); }
                c.DrawGeometry(Brushes.Black, null, tri);
            }
            var bmp = new RenderTargetBitmap(400, 225, 96, 96, PixelFormats.Pbgra32);
            bmp.Render(dv);
            bmp.Freeze();
            return bmp;
        }

        // The clipboard image came from a screenshot tool: it owns the clipboard, or it was in front when it changed
        public static bool FromTool(string ownerExe, string foregroundExe)
        {
            foreach (string exe in new[] { ownerExe, foregroundExe })
                if (!string.IsNullOrEmpty(exe) && Array.IndexOf(Tools, Path.GetFileName(exe).ToLowerInvariant()) >= 0) return true;
            return false;
        }

        public static string FileName(DateTime at) { return "Screenshot " + at.ToString("yyyy-MM-dd HHmmss") + ".png"; }

        static string ExeOf(IntPtr h)
        {
            if (h == IntPtr.Zero) return null;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            return pid == 0 ? null : Native.ProcessPath(pid);
        }

        static bool Recent { get { return current != null && !current.Leaving && (DateTime.UtcNow - shownAt).TotalSeconds < MergeSeconds; } }

        static void Later(int ms, Action a)
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); a(); };
            t.Start();
        }

        static void OnClipboard(int tries)
        {
            try
            {
                if (!Settings.On("screenshot_thumb", true) || Glass.Focus.GameHold() != null || Recent) return; // (Recent: the file of this screenshot came first; off: no reading the image at all)
                IntPtr owner = GetClipboardOwner();
                int pid = 0;
                if (owner != IntPtr.Zero) Native.GetWindowThreadProcessId(owner, out pid);
                if (pid == Native.Pid) return; // Glass's own copy
                if (!FromTool(ExeOf(owner), ExeOf(Native.GetForegroundWindow())) || !System.Windows.Clipboard.ContainsImage()) return;
                byte[] png = ClipboardPng();
                if (png != null) Show(Decode(new MemoryStream(png)), null, png);
            }
            catch (Exception e)
            {
                if (tries > 1) Later(200, () => OnClipboard(tries - 1)); // the tool may still hold the clipboard open
                else Log.Write(e);
            }
        }

        static byte[] ClipboardPng()
        {
            var data = System.Windows.Clipboard.GetDataObject();
            var ms = data != null && data.GetDataPresent("PNG") ? data.GetData("PNG") as MemoryStream : null;
            if (ms != null) return ms.ToArray();
            using (var bmp = System.Windows.Forms.Clipboard.GetImage()) // the DIB: WPF's own GetImage garbles some of them
            {
                if (bmp == null) return null;
                using (var o = new MemoryStream()) { bmp.Save(o, System.Drawing.Imaging.ImageFormat.Png); return o.ToArray(); }
            }
        }

        static void OnFile(string path, int tries)
        {
            if (!Settings.On("screenshot_thumb", true) || ours.Contains(path) || Glass.Focus.GameHold() != null) return;
            if (current != null && string.Equals(current.File, path, StringComparison.OrdinalIgnoreCase)) return; // (created, then renamed: same file)
            if (Recent && current.File == null) { current.File = path; return; } // the clipboard copy came first: same screenshot, now saved
            BitmapSource img = null;
            try { using (var f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) img = IsVideo(path) ? VideoTile() : Decode(f); }
            catch { }
            if (img != null) Show(img, path, null);
            else if (tries > 1) Later(300, () => OnFile(path, tries - 1)); // still being written
        }

        static BitmapSource Decode(Stream s)
        {
            var b = new BitmapImage();
            b.BeginInit();
            b.StreamSource = s;
            b.CacheOption = BitmapCacheOption.OnLoad;
            b.DecodePixelWidth = 400; // 2x the card: sharp at 200% scale, small in memory
            b.EndInit();
            b.Freeze();
            return b;
        }

        static void Show(BitmapSource img, string file, byte[] png)
        {
            if (!Settings.On("screenshot_thumb", true)) return; // (switched off in Settings > Desktop)
            if (current != null) current.Dismiss(); // the newest replaces the one before
            current = new ShotThumb(img, file, png);
            current.Closed += (s, e) => { if (current == s) current = null; }; // (its picture and PNG bytes stayed in RAM)
            shownAt = DateTime.UtcNow;
            current.Show();
        }

        // Clipboard-only screenshots are saved (as you'd expect from macOS) before they're dragged or opened
        internal static string Save(byte[] png)
        {
            string dir = Folder();
            Directory.CreateDirectory(dir);
            string path = Path.Combine(dir, FileName(DateTime.Now));
            for (int n = 2; File.Exists(path); n++) path = Path.Combine(dir, Path.GetFileNameWithoutExtension(FileName(DateTime.Now)) + " (" + n + ").png");
            ours.Add(path);
            File.WriteAllBytes(path, png);
            return path;
        }

        // Snipping Tool's editor (as you, through Explorer); the default image app if Snipping Tool isn't there
        internal static void Edit(string path)
        {
            if (IsVideo(path)) { Catalog.Open(path); return; }
            if (ShareX.Installed && ShareX.Run(ShareX.EditorArgs(path))) return; // ShareX's own image editor
            bool snip = false;
            try { using (var k = Microsoft.Win32.Registry.ClassesRoot.OpenSubKey("ms-screensketch")) snip = k != null; } catch { }
            Catalog.Open(snip ? "ms-screensketch:edit?source=Glass&isTemporary=false&filePath=" + Uri.EscapeDataString(path) : path);
        }

        // The picture's size inside the card: fitted into max (aspect kept)
        public static Size Fit(double w, double h, double maxW, double maxH)
        {
            double k = Math.Min(maxW / Math.Max(1, w), maxH / Math.Max(1, h));
            return new Size(Math.Round(w * k), Math.Round(h * k));
        }

        public const double CardWidth = 200, Pad = 7, MaxPic = 140;

        // The card's content: the rounded picture and the x (shown on hover). Public for the off-screen look test.
        public static Grid Card(BitmapSource img, Action close, Action copy = null, Action upload = null, Action delete = null)
        {
            Size s = Fit(img.PixelWidth, img.PixelHeight, CardWidth - 2 * Pad, MaxPic);
            var brush = new ImageBrush(img) { Stretch = Stretch.Fill };
            RenderOptions.SetBitmapScalingMode(brush, BitmapScalingMode.HighQuality);
            var pic = new Border { Width = s.Width, Height = s.Height, CornerRadius = new CornerRadius(9), Background = brush, BorderBrush = Theme.Faint, BorderThickness = new Thickness(0.5), Margin = new Thickness(Pad), HorizontalAlignment = HorizontalAlignment.Center, Cursor = Cursors.Hand };
            var x = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = Theme.Bar, BorderBrush = Theme.Faint, BorderThickness = new Thickness(0.5), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(3, 3, 0, 0), Opacity = 0, Child = Dropdown.Glyph("\uE711", 8, Theme.Primary), Cursor = Cursors.Hand };
            x.MouseLeftButtonUp += (o, e) => { close(); e.Handled = true; };
            var g = new Grid();
            g.Children.Add(pic);
            g.Children.Add(x);
            Border pill = null;
            if (copy != null)
            {
                // Copy / Upload over the bottom of the picture, shown on hover (a fade: nothing is laid out again)
                var row = new StackPanel { Orientation = Orientation.Horizontal };
                row.Children.Add(PillButton("Copy", copy));
                if (upload != null) row.Children.Add(PillButton("Upload", upload));
                if (delete != null) row.Children.Add(PillButton("Delete", delete));
                pill = new Border { CornerRadius = new CornerRadius(12), Background = Theme.Bar, BorderBrush = Theme.Faint, BorderThickness = new Thickness(0.5), Padding = new Thickness(2), Opacity = 0,
                    HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 13), Child = row };
                g.Children.Add(pill);
            }
            g.MouseEnter += (o, e) => { GlassWindow.Fade(x, 1, 120); if (pill != null) GlassWindow.Fade(pill, 1, 120); };
            g.MouseLeave += (o, e) => { GlassWindow.Fade(x, 0, 200); if (pill != null) GlassWindow.Fade(pill, 0, 200); };
            return g;
        }

        // To the Recycle Bin (it can be put back), no questions, no dialog
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct ShFileOp { public IntPtr hwnd; public uint func; public string from, to; public ushort flags; public bool aborted; public IntPtr names; public string title; }
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern int SHFileOperation(ref ShFileOp op);
        internal static bool Recycle(string path)
        {
            var op = new ShFileOp { func = 3, from = path + "\0\0", flags = 0x0040 | 0x0010 | 0x0004 | 0x0400 }; // FO_DELETE: allow undo, no confirmation, silent, no error box
            return SHFileOperation(ref op) == 0 && !op.aborted;
        }

        static FrameworkElement PillButton(string text, Action run)
        {
            Border b = Theme.Hover(new Border { CornerRadius = new CornerRadius(10), Padding = new Thickness(9, 3, 9, 4), Cursor = Cursors.Hand, Background = Brushes.Transparent,
                Child = new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Primary } }, Brushes.Transparent);
            b.MouseLeftButtonUp += (o, e) => { e.Handled = true; run(); };
            return b;
        }

        public static string Check()
        {
            bool names = FileName(new DateTime(2026, 12, 5, 19, 3, 7)) == "Screenshot 2026-12-05 190307.png";
            bool tools = FromTool(@"C:\Program Files (x86)\Skillbrains\lightshot\5.5.0.7\Lightshot.exe", null) && FromTool(null, @"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11\SnippingTool\SnippingTool.exe")
                && FromTool(@"C:\Windows\SystemApps\ScreenClippingHost.exe", @"C:\x\chrome.exe") && !FromTool(@"C:\x\chrome.exe", @"C:\x\Discord.exe") && !FromTool(null, null) && !FromTool("", "");
            bool folders = Counts("Screenshot 2026-12-05 190307.png", false) && Counts("x.JPG", false) && !Counts("x.tmp", false) && !Counts("x.png.part", false)
                && Counts("Screenshot_3.png", true) && !Counts("photo.png", true) && !Counts(null, false)
                && Counts("x.gif", false) && !Counts("rec.mp4", false) && IsVideo("a.MP4") && IsVideo("b.webm") && !IsVideo("a.png") && !IsVideo(null);
            Size a = Fit(1920, 1080, 186, 140), b = Fit(400, 1600, 186, 140);
            bool fit = a.Width == 186 && a.Height == 105 && b.Height == 140 && b.Width == 35;
            bool f6 = !F6Free(@"C:\Program Files\Google\Chrome\Application\chrome.exe") && !F6Free(@"C:\Windows\explorer.exe") && !F6Free(@"C:\x\EXCEL.EXE") && !F6Free(@"C:\x\msedge.exe")
                && F6Free(@"C:\x\Discord.exe") && F6Free(@"C:\x\code.exe") && F6Free(null) && F6Free("");
            folders &= f6;
            return (names && tools && folders && fit ? "PASS" : "FAIL") + " screenshot thumbnail: file names" + (names ? "" : "(x)") + ", tool owners" + (tools ? "" : "(x)") + ", watched names" + (folders ? "" : "(x)") + ", fit" + (fit ? "" : "(x)");
        }
    }

    // The floating card. Never takes focus (like a notification banner)
    public class ShotThumb : GlassWindow
    {
        public string File;      // the saved screenshot (null: only on the clipboard so far)
        readonly byte[] png;     // the clipboard image, saved on first drag or click
        public bool Leaving;
        bool draggingOut;
        readonly DispatcherTimer life = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
        readonly double width;

        public ShotThumb(BitmapSource img, string file, byte[] png)
        {
            File = file;
            this.png = png;
            NoActivate = true;
            ShowActivated = false;
            Topmost = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 16;
            BackdropFill = Theme.Bar; // (no first read at the off-screen start of the slide; the glass is read once it has arrived)
            Grid card = Screenshot.Card(img, Dismiss, CopyOut, ShareX.Installed ? (Action)Upload : null, Remove);
            card.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            width = Math.Max(90, card.DesiredSize.Width);
            Root.Children.Add(card);
            GlassWidth = width;
            Root.Height = card.DesiredSize.Height;
            Height = Root.Height + 2 * Shadow;
            Top = SystemParameters.PrimaryScreenHeight - (Dock.PillHeight + Dock.Gap + 14) - Root.Height - Shadow; // above the dock
            Left = Rest;
            life.Tick += (s, e) => { if ((!IsMouseOver && !draggingOut) || Glass.Focus.GameHold() != null) Dismiss(); };
            Loaded += (s, e) =>
            {
                life.Start();
                if (Motion.Rich("screenshot"))
                {
                    // Settings > Animations "Screenshot": a white flash (260 ms), then the picture shrinks into the corner (500 ms).
                    // (a little: it can only grow into its own window's margin, not from the whole screen)
                    var flash = new Border { Background = Brushes.White, Opacity = 0.85, IsHitTestVisible = false, CornerRadius = new CornerRadius(12) };
                    card.Children.Add(flash);
                    var gone = new DoubleAnimation(0.85, 0, TimeSpan.FromMilliseconds(Motion.Ms("screenshot", 260))) { EasingFunction = Motion.Decelerate };
                    gone.Completed += (x, y) => card.Children.Remove(flash);
                    flash.BeginAnimation(OpacityProperty, gone);
                    Shrink(1.12, new Point(1, 1), Motion.Ms("screenshot", 260), Motion.Ms("screenshot", 500));
                    return;
                }
                SpringIn(0.94);
                BeginAnimation(LeftProperty, new DoubleAnimation(Rest + 70, Rest, TimeSpan.FromMilliseconds(320)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
            };
            card.Children[0].MouseLeftButtonUp += (s, e) => { if (Leaving || draggingOut) return; string f = Saved(); if (f != null) Screenshot.Edit(f); Dismiss(); };
            Gestures();
        }

        double Rest { get { return SystemParameters.PrimaryScreenWidth - 12 - width - Shadow; } }

        // The picture (and the file) on the clipboard, ready to paste into any app
        void CopyOut()
        {
            string f = Saved();
            if (f == null) return;
            try
            {
                var data = new DataObject();
                data.SetFileDropList(new System.Collections.Specialized.StringCollection { f });
                if (!Screenshot.IsVideo(f))
                {
                    var b = new BitmapImage();
                    b.BeginInit(); b.UriSource = new Uri(f); b.CacheOption = BitmapCacheOption.OnLoad; b.EndInit(); b.Freeze();
                    data.SetImage(b);
                }
                System.Windows.Clipboard.SetDataObject(data, true);
            }
            catch (Exception e) { Log.Write("screenshot copy failed: " + e.GetType().Name); }
            Dismiss();
        }

        // The screenshot isn't wanted: its file goes to the Recycle Bin (a clipboard-only one was never saved)
        void Remove()
        {
            long since = DateTime.UtcNow.ToFileTimeUtc();
            if (File != null && !Screenshot.Recycle(File)) Log.Write("screenshot delete failed");
            else if (File != null) { string gone = File; Confirmations.Show("trash", "\uE74D", 1, n => n == 1 ? "Screenshot moved to the Trash" : "Moved " + Confirmations.Items(n) + " to the Trash", () => Confirmations.Restore(new[] { gone }, since)); }
            Dismiss();
        }

        // ShareX's own upload (to wherever the owner set it up to send)
        void Upload() { string f = Saved(); if (f != null) ShareX.Run(ShareX.UploadArgs(f)); Dismiss(); }

        string Saved()
        {
            try { if (File == null && png != null) File = Screenshot.Save(png); }
            catch (Exception e) { Log.Write("screenshot save failed: " + e.GetType().Name); } // (its message names the file's path)
            return File;
        }

        // Press and move: rightwards = swipe it away (like a banner), any other way = drag the file out into an app.
        // A press that doesn't move stays a click (markup)
        void Gestures()
        {
            POINT down = new POINT();
            bool pressed = false, swiping = false;
            PreviewMouseLeftButtonDown += (s, e) => { Native.GetCursorPos(out down); pressed = true; swiping = false; };
            PreviewMouseMove += (s, e) =>
            {
                if (!pressed || Leaving || e.LeftButton != MouseButtonState.Pressed) return;
                POINT p; Native.GetCursorPos(out p);
                double dx = (p.X - down.X) / Dpi, dy = (p.Y - down.Y) / Dpi;
                if (!swiping)
                {
                    if (Math.Abs(dx) < 6 && Math.Abs(dy) < 6) return;
                    if (dx > 0 && dx > 2 * Math.Abs(dy)) { swiping = true; CaptureMouse(); life.Stop(); BeginAnimation(LeftProperty, null); BeginAnimation(OpacityProperty, null); }
                    else { pressed = false; DragFile(); return; }
                }
                Left = Rest + Math.Max(0, dx);
                Opacity = Math.Max(0.15, 1 - dx / 200);
            };
            PreviewMouseLeftButtonUp += (s, e) =>
            {
                pressed = false;
                if (!swiping) return;
                swiping = false; // (before releasing: LostMouseCapture must not snap back a real swipe)
                ReleaseMouseCapture();
                e.Handled = true; // (not a click)
                if (Left - Rest > 60) { FlyAway(); return; }
                SnapBack();
            };
            LostMouseCapture += (s, e) => { if (!swiping) return; swiping = pressed = false; SnapBack(); };
        }

        void DragFile()
        {
            string f = Saved();
            if (f == null) return;
            draggingOut = true;
            life.Stop();
            Opacity = 0.5;
            DragOut.Start(new[] { f }, dropped =>
            {
                draggingOut = false;
                if (dropped) { Dismiss(); return; }
                Opacity = 1;
                life.Start();
            });
        }

        void SnapBack()
        {
            var back = new DoubleAnimation(Rest, TimeSpan.FromMilliseconds(260)) { EasingFunction = new Spring() };
            back.Completed += (s, e) => { BeginAnimation(LeftProperty, null); Left = Rest; };
            BeginAnimation(LeftProperty, back);
            BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(200)));
            life.Start();
        }

        void FlyAway()
        {
            Leaving = true;
            life.Stop();
            var away = new DoubleAnimation(SystemParameters.PrimaryScreenWidth + 10, TimeSpan.FromMilliseconds(180)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
            away.Completed += (s, e) => Close();
            BeginAnimation(LeftProperty, away);
            BeginAnimation(OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(180)));
        }

        public void Dismiss()
        {
            if (Leaving) return;
            Leaving = true;
            life.Stop();
            SpringOut(0.95, Close);
        }
    }

    // The capture toolbar (Ctrl+Shift+5): pick what to capture, a timer, then Capture. ShareX does the capturing when it is installed;
    // without it only Area works (Windows' own Snipping Tool) and the winget command to get ShareX is shown. Never takes focus,
    // so "Window" still means the window you were in
    public class ShotBar : GlassWindow
    {
        static ShotBar current;
        static readonly string[][] Modes =
        {
            new[] { "Area", "\u2B1A" }, new[] { "Window", "\u25AD" }, new[] { "Full screen", "\u25A3" }, new[] { "Record", "\u25CF" }, new[] { "Scrolling", "\u21E9" }, new[] { "Text", "Aa" }
        };
        static readonly Brush Blue = Freeze(new SolidColorBrush(Color.FromRgb(10, 132, 255)));
        static readonly Brush RedDot = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        static Brush Freeze(Brush b) { b.Freeze(); return b; }
        readonly Border[] tiles = new Border[6];
        readonly TextBlock goText;
        ShotMode mode;
        bool leaving, busy;

        public static void Toggle()
        {
            if (ShareX.Recording) { ShareX.StopRecording(); return; } // the shortcut again stops a recording
            if (current != null && !current.leaving) { current.Dismiss(); return; }
            current = new ShotBar();
            current.Closed += (s, e) => { if (current == s) current = null; };
            current.Show();
        }

        ShotBar()
        {
            NoActivate = true;
            ShowActivated = false;
            Topmost = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 26;
            BackdropFill = Theme.Bar;
            bool sx = ShareX.Installed;
            ShotMode saved;
            if (!Enum.TryParse(Settings.Get("shot_mode", "Area"), out saved)) saved = ShotMode.Area;
            mode = sx ? saved : ShotMode.Area; // (the last mode is remembered; without ShareX only Area exists)
            var col = new StackPanel { Margin = new Thickness(10, 8, 10, 8) };
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            for (int i = 0; i < Modes.Length; i++)
            {
                ShotMode m = (ShotMode)i;
                bool on = sx || m == ShotMode.Area;
                var t = new StackPanel { Margin = new Thickness(8, 4, 8, 4) };
                t.Children.Add(new TextBlock { Text = Modes[i][1], FontFamily = Theme.Text, FontSize = 17, Foreground = m == ShotMode.Record ? RedDot : Theme.Primary, HorizontalAlignment = HorizontalAlignment.Center });
                t.Children.Add(new TextBlock { Text = Modes[i][0], FontFamily = Theme.Text, FontSize = 11, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 2, 0, 0) });
                var b = new Border { CornerRadius = new CornerRadius(12), Child = t, MinWidth = 62, Opacity = on ? 1 : 0.35, Background = Brushes.Transparent, Cursor = on ? Cursors.Hand : Cursors.Arrow };
                tiles[i] = b;
                if (on)
                {
                    b.MouseLeftButtonUp += (s, e) => Pick(m);
                    b.MouseEnter += (s, e) => { if (m != mode) b.Background = Theme.Fill; };
                    b.MouseLeave += (s, e) => { if (m != mode) b.Background = Brushes.Transparent; };
                }
                row.Children.Add(b);
            }
            row.Children.Add(new System.Windows.Shapes.Rectangle { Width = 1, Height = 30, Fill = Theme.Faint, Margin = new Thickness(8, 0, 8, 0) });
            var opt = Theme.Hover(new Border { CornerRadius = new CornerRadius(15), Padding = new Thickness(12, 6, 12, 7), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, Background = Brushes.Transparent,
                Child = new TextBlock { Text = "Options \u25BE", FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary } }, Brushes.Transparent);
            opt.MouseLeftButtonUp += (s, e) => Options();
            row.Children.Add(opt);
            goText = new TextBlock { FontFamily = Theme.Text, FontSize = 13.5, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White };
            var go = new Border { CornerRadius = new CornerRadius(16), Padding = new Thickness(20, 7, 20, 8), Margin = new Thickness(8, 0, 4, 0), Background = Blue, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, Child = goText };
            go.MouseLeftButtonUp += (s, e) => Go();
            row.Children.Add(go);
            var x = Theme.Hover(new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(11), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 2, 0), Background = Brushes.Transparent,
                Child = new TextBlock { Text = "\u2715", FontFamily = Theme.Text, FontSize = 10, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center } }, Brushes.Transparent);
            x.MouseLeftButtonUp += (s, e) => Dismiss();
            row.Children.Add(x);
            col.Children.Add(row);
            if (!sx) col.Children.Add(InstallNote());
            Pick(mode);
            col.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            double w = col.DesiredSize.Width;
            Root.Children.Add(col);
            GlassWidth = w;
            Root.Height = col.DesiredSize.Height;
            Height = Root.Height + 2 * Shadow;
            Left = (SystemParameters.PrimaryScreenWidth - w) / 2 - Shadow;
            Top = SystemParameters.PrimaryScreenHeight - (Dock.PillHeight + Dock.Gap + 18) - Root.Height - Shadow;
            Loaded += (s, e) => SpringIn(0.94);
        }

        // No ShareX: say what it adds and give the exact command (the owner runs it; Glass never installs anything)
        FrameworkElement InstallNote()
        {
            var note = new StackPanel { Margin = new Thickness(6, 2, 6, 4) };
            note.Children.Add(new TextBlock { Text = "Install ShareX for recording, scrolling capture and text grab", FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center });
            var cmd = new TextBlock { Text = ShareX.InstallCommand + "   (click to copy)", FontFamily = new FontFamily("Consolas"), FontSize = 12, Foreground = Theme.Primary };
            var chip = Theme.Hover(new Border { CornerRadius = new CornerRadius(9), Padding = new Thickness(10, 4, 10, 5), Margin = new Thickness(0, 5, 0, 0), Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Center, Background = Theme.Fill, Child = cmd }, Theme.Fill);
            chip.MouseLeftButtonUp += (s, e) =>
            {
                try { System.Windows.Clipboard.SetText(ShareX.InstallCommand); cmd.Text = ShareX.InstallCommand + "   (copied)"; } catch (Exception ex) { Log.Write("copy failed: " + ex.GetType().Name); }
            };
            note.Children.Add(chip);
            return note;
        }

        void Pick(ShotMode m)
        {
            mode = m;
            if (ShareX.Installed) Settings.Set("shot_mode", m.ToString());
            for (int i = 0; i < tiles.Length; i++) tiles[i].Background = (ShotMode)i == mode ? Theme.FillHover : Brushes.Transparent;
            goText.Text = m == ShotMode.Record ? "Record" : m == ShotMode.Text ? "Grab text" : "Capture";
        }

        static int Timer { get { int n; return int.TryParse(Settings.Get("shot_timer", "0"), out n) && (n == 3 || n == 5 || n == 10) ? n : 0; } }

        // ShareX's own switches (cursor, where to save) live in ShareX's settings, not on its command line: set them there
        void Options()
        {
            var rows = new List<GlassMenu.Row>();
            foreach (int sec in new[] { 0, 3, 5, 10 })
                rows.Add(new GlassMenu.Row((Timer == sec ? "\u2713 " : "") + (sec == 0 ? "No timer" : "Timer " + sec + " s"), () => Settings.Set("shot_timer", sec.ToString())));
            rows.Add(GlassMenu.Row.Line);
            rows.Add(new GlassMenu.Row("Open screenshots folder", () =>
            {
                string f = ShareX.Installed ? ShareX.OutputFolder() : Screenshot.Folder();
                if (Directory.Exists(f)) Catalog.Open(f);
            }));
            if (ShareX.Installed) rows.Add(new GlassMenu.Row("Open ShareX", () => ShareX.Run("")));
            POINT p;
            Native.GetCursorPos(out p);
            GlassMenu.Show(rows, new Point(p.X / App.SystemDpi, p.Y / App.SystemDpi), true, true);
        }

        void Go()
        {
            if (busy || leaving) return;
            busy = true;
            int n = Timer;
            if (n <= 0) { Fire(); return; }
            goText.Text = n + "\u2026";
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            t.Tick += (s, e) => { n--; if (n > 0) goText.Text = n + "\u2026"; else { t.Stop(); Fire(); } };
            t.Start();
        }

        // The bar is gone before the capture starts (a full-screen grab must not show it)
        void Fire()
        {
            ShotMode m = mode;
            Dismiss();
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(380) };
            t.Tick += (s, e) =>
            {
                t.Stop();
                if (ShareX.Usable(m)) ShareX.Capture(m); else Catalog.Open("ms-screenclip:");
            };
            t.Start();
        }

        public void Dismiss()
        {
            if (leaving) return;
            leaving = true;
            SpringOut(0.95, Close);
        }
    }
}
