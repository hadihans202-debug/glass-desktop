// Live Text: the screen freezes (a dimmed copy of it), you drag a box over any text, and Windows' own on-device
// OCR (Windows.Media.Ocr, nothing leaves the PC) reads it; the text goes to the clipboard and a banner says so.
// Esc or a click without dragging cancels. Started from Spotlight ("Live Text").
using System;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using Windows.Graphics.Imaging;
using Windows.Media.Ocr;

namespace Glass
{
    public class LiveText : Window
    {
        readonly System.Drawing.Bitmap screen;
        readonly Canvas canvas = new Canvas();
        readonly Rectangle box = new Rectangle { Stroke = Brushes.White, StrokeThickness = 1.5, Fill = new SolidColorBrush(Color.FromArgb(40, 255, 255, 255)), Visibility = Visibility.Collapsed };
        Point start;
        bool dragging;

        public static void Start()
        {
            var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            var shot = new System.Drawing.Bitmap(b.Width, b.Height, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            using (var g = System.Drawing.Graphics.FromImage(shot)) g.CopyFromScreen(b.Left, b.Top, 0, 0, b.Size); // before our window shows
            var w = new LiveText(shot);
            w.Show();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero); // Alt tap: Glass may take the foreground (for Esc)
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(new WindowInteropHelper(w).Handle);
            w.Activate();
        }

        LiveText(System.Drawing.Bitmap shot)
        {
            screen = shot;
            WindowStyle = WindowStyle.None;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            Topmost = true;
            Left = 0; Top = 0;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;
            Cursor = Cursors.Cross;
            IntPtr hb = shot.GetHbitmap();
            try { canvas.Background = new ImageBrush(Imaging.CreateBitmapSourceFromHBitmap(hb, IntPtr.Zero, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions())); }
            finally { Native.DeleteObject(hb); }
            var dim = new Rectangle { Width = Width, Height = Height, Fill = new SolidColorBrush(Color.FromArgb(90, 0, 0, 0)), IsHitTestVisible = false };
            canvas.Children.Add(dim);
            canvas.Children.Add(box);
            var hint = new TextBlock { Text = "Drag over text to copy it  ·  Esc to cancel", FontFamily = Theme.Text, FontSize = 14, Foreground = Brushes.White, IsHitTestVisible = false };
            hint.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(hint, (Width - hint.DesiredSize.Width) / 2);
            Canvas.SetTop(hint, MenuBar.BarHeight + 14);
            canvas.Children.Add(hint);
            Content = canvas;
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Close(); };
            MouseLeftButtonDown += (s, e) => { start = e.GetPosition(canvas); dragging = true; CaptureMouse(); };
            MouseMove += (s, e) =>
            {
                if (!dragging) return;
                Rect r = new Rect(start, e.GetPosition(canvas));
                Canvas.SetLeft(box, r.Left); Canvas.SetTop(box, r.Top);
                box.Width = r.Width; box.Height = r.Height;
                box.Visibility = Visibility.Visible;
            };
            MouseLeftButtonUp += (s, e) =>
            {
                if (!dragging) return;
                dragging = false;
                ReleaseMouseCapture();
                Rect r = new Rect(start, e.GetPosition(canvas));
                bool keep = r.Width > 6 && r.Height > 6;
                reading = keep; // (closing below would otherwise throw the screen copy away before it's read)
                Close();
                if (keep) Read(r);
            };
            Deactivated += (s, e) => { if (IsLoaded) Close(); };
            Closed += (s, e) => { if (!reading) screen.Dispose(); };
        }

        bool reading;

        // The box (WPF units) cut from the frozen screen at full resolution, then read by Windows' OCR
        void Read(Rect r)
        {
            reading = true;
            double k = screen.Width / Width;
            var px = new System.Drawing.Rectangle((int)(r.Left * k), (int)(r.Top * k), Math.Max(1, (int)(r.Width * k)), Math.Max(1, (int)(r.Height * k)));
            px.Intersect(new System.Drawing.Rectangle(0, 0, screen.Width, screen.Height));
            byte[] bgra;
            int w = px.Width, h = px.Height;
            using (System.Drawing.Bitmap crop = screen.Clone(px, System.Drawing.Imaging.PixelFormat.Format32bppArgb))
            {
                var data = crop.LockBits(new System.Drawing.Rectangle(0, 0, w, h), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
                bgra = new byte[w * h * 4];
                for (int y = 0; y < h; y++) System.Runtime.InteropServices.Marshal.Copy(data.Scan0 + y * data.Stride, bgra, y * w * 4, w * 4);
                crop.UnlockBits(data);
            }
            screen.Dispose();
            OcrEngine engine = OcrEngine.TryCreateFromUserProfileLanguages();
            if (engine == null) { Tell("Live Text needs a Windows language with text recognition (Settings > Language)"); return; }
            var writer = new global::Windows.Storage.Streams.DataWriter(); // the pixels as a WinRT buffer (no .NET bridge needed)
            writer.WriteBytes(bgra);
            SoftwareBitmap bmp = SoftwareBitmap.CreateCopyFromBuffer(writer.DetachBuffer(), BitmapPixelFormat.Bgra8, w, h, BitmapAlphaMode.Premultiplied);
            WinRt.Then(engine.RecognizeAsync(bmp), result =>
            {
                string text = string.Join("\r\n", result.Lines.Select(l => l.Text));
                if (text.Trim().Length == 0) { Tell("No text found there"); return; }
                Clipboard.SetText(text);
                Tell("Copied " + result.Lines.Count + (result.Lines.Count == 1 ? " line" : " lines") + ": " + (text.Length > 80 ? text.Substring(0, 79) + "…" : text));
            });
        }

        static void Tell(string body) { Banner.Pop(new Note { App = "Live Text", Title = "Live Text", Body = body, When = DateTime.Now }); }
    }
}
