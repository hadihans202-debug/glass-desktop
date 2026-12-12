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

        static readonly string[] Tools = { "lightshot.exe", "snippingtool.exe", "screenclippinghost.exe", "screensketch.exe" };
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
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Pictures\Screenshots (FOLDERID_Screenshots; it can be moved)
        static string Folder()
        {
            string f = null;
            try { f = Native.KnownFolder(new Guid("b7bede81-df94-4682-a7d8-57a52620b86f")); } catch { }
            return string.IsNullOrEmpty(f) ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "Screenshots") : f;
        }

        static void Watch(string dir, bool lightshot)
        {
            var w = new FileSystemWatcher(dir) { NotifyFilter = NotifyFilters.FileName, IncludeSubdirectories = false };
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
            if (ext != ".png" && ext != ".jpg" && ext != ".jpeg" && ext != ".bmp") return false;
            return !lightshotFolder || Path.GetFileName(name).StartsWith("Screenshot", StringComparison.OrdinalIgnoreCase);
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
            try { using (var f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) img = Decode(f); }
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
        public static Grid Card(BitmapSource img, Action close)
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
            g.MouseEnter += (o, e) => GlassWindow.Fade(x, 1, 120);
            g.MouseLeave += (o, e) => GlassWindow.Fade(x, 0, 200);
            return g;
        }

        public static string Check()
        {
            bool names = FileName(new DateTime(2026, 12, 5, 19, 3, 7)) == "Screenshot 2026-12-05 190307.png";
            bool tools = FromTool(@"C:\Program Files (x86)\Skillbrains\lightshot\5.5.0.7\Lightshot.exe", null) && FromTool(null, @"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11\SnippingTool\SnippingTool.exe")
                && FromTool(@"C:\Windows\SystemApps\ScreenClippingHost.exe", @"C:\x\chrome.exe") && !FromTool(@"C:\x\chrome.exe", @"C:\x\Discord.exe") && !FromTool(null, null) && !FromTool("", "");
            bool folders = Counts("Screenshot 2026-12-05 190307.png", false) && Counts("x.JPG", false) && !Counts("x.tmp", false) && !Counts("x.png.part", false)
                && Counts("Screenshot_3.png", true) && !Counts("photo.png", true) && !Counts(null, false);
            Size a = Fit(1920, 1080, 186, 140), b = Fit(400, 1600, 186, 140);
            bool fit = a.Width == 186 && a.Height == 105 && b.Height == 140 && b.Width == 35;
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
        readonly DispatcherTimer life = new DispatcherTimer { Interval = TimeSpan.FromSeconds(6) };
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
            Grid card = Screenshot.Card(img, Dismiss);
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
}
