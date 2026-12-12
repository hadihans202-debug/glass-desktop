// Live Text: only when you ask for it (Spotlight "Live Text"). The screen freezes (a dimmed copy of it) and Windows' own
// on-device OCR (Windows.Media.Ocr, nothing leaves the PC) reads it. Every line of text it finds gets a soft blue highlight:
// click one to pick it, drag over several, Ctrl+A for all. A bar at the bottom works on what is picked (or on everything if
// nothing is): Copy, Search, Translate, and for each email, link, phone number or date found: Mail / Open / Call / Add event,
// with a Copy of that piece. Search and Translate open your browser only when you press them; nothing is sent by itself.
// Esc closes.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.RegularExpressions;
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
    // What looks like an email, link, phone number or date in some text
    public static class TextBits
    {
        public class Bit { public string Kind, Text; public int At; }

        const string Month = @"(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\.?";
        const string Week = @"(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]*\.?";
        const string Day = @"\d{1,2}(?:st|nd|rd|th)?";
        static readonly Regex Email = new Regex(@"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)*\.[A-Za-z]{2,}", RegexOptions.Compiled);
        static readonly Regex Link = new Regex(@"(?:https?://|www\.)[^\s<>""']+|\b[a-z0-9\-]+(?:\.[a-z0-9\-]+)*\.(?:com|org|net|io|dev|app|co|uk|de|fr|edu|gov|info|me)\b(?:/[^\s<>""']*)?", RegexOptions.Compiled | RegexOptions.IgnoreCase);
        static readonly Regex Phone = new Regex(@"\+?\(?\d[\d\s().\-]{5,}\d", RegexOptions.Compiled);
        static readonly Regex[] Dates =
        {
            new Regex(@"\b\d{4}-\d{2}-\d{2}\b", RegexOptions.Compiled),
            new Regex(@"\b\d{1,2}[/.]\d{1,2}[/.]\d{2,4}\b", RegexOptions.Compiled),
            new Regex(@"\b(?:" + Week + @",?\s+)?" + Month + @"\s+" + Day + @"(?:,?\s+\d{4})?\b", RegexOptions.Compiled | RegexOptions.IgnoreCase),
            new Regex(@"\b(?:" + Week + @",?\s+)?" + Day + @"\s+(?:of\s+)?" + Month + @"(?:,?\s+\d{4})?", RegexOptions.Compiled | RegexOptions.IgnoreCase),
            new Regex(@"\b" + Week + @"\s+(?:at\s+)?\d{1,2}(?::\d{2})?\s?(?:am|pm)\b", RegexOptions.Compiled | RegexOptions.IgnoreCase),
        };

        public static List<Bit> Find(string text)
        {
            var list = new List<Bit>();
            Action<string, MatchCollection, bool> add = (kind, ms, trim) =>
            {
                foreach (Match m in ms)
                {
                    string t = trim ? m.Value.TrimEnd('.', ',', ';', ':', ')', '!', '?', ' ') : m.Value.Trim();
                    int at = m.Index;
                    if (t.Length == 0 || list.Any(b => at < b.At + b.Text.Length && b.At < at + t.Length)) continue; // (inside one already found)
                    list.Add(new Bit { Kind = kind, Text = t, At = at });
                }
            };
            add("email", Email.Matches(text), true);
            foreach (Regex d in Dates) add("date", d.Matches(text), false);
            var ph = new List<Match>();
            foreach (Match m in Phone.Matches(text))
            {
                int digits = m.Value.Count(char.IsDigit);
                if (digits >= 7 && digits <= 15 && m.Value.Any(c => !char.IsDigit(c))) ph.Add(m); // (a bare run of digits is a number, not a phone)
            }
            AddMatches(list, "phone", ph, false);
            add("link", Link.Matches(text), true);
            list.Sort((a, b) => a.At.CompareTo(b.At));
            return list;
        }

        static void AddMatches(List<Bit> list, string kind, List<Match> ms, bool trim)
        {
            foreach (Match m in ms)
            {
                string t = m.Value.Trim();
                int at = m.Index;
                if (list.Any(b => at < b.At + b.Text.Length && b.At < at + t.Length)) continue;
                list.Add(new Bit { Kind = kind, Text = t, At = at });
            }
        }

        public static string Check()
        {
            var bad = new List<string>();
            string sample = "Mail ana@example.com or call +1 (555) 123-4567, see www.example.org/docs. Lunch Fri 13 Dec at 1pm, due 2026-12-31 and 12/24/2026.";
            List<Bit> bits = Find(sample);
            Func<string, int> n = k => bits.Count(b => b.Kind == k);
            if (n("email") != 1 || bits.First(b => b.Kind == "email").Text != "ana@example.com") bad.Add("email");
            if (n("phone") != 1 || bits.First(b => b.Kind == "phone").Text != "+1 (555) 123-4567") bad.Add("phone " + string.Join("|", bits.Where(b => b.Kind == "phone").Select(b => b.Text)));
            if (n("link") != 1 || bits.First(b => b.Kind == "link").Text != "www.example.org/docs") bad.Add("link " + string.Join("|", bits.Where(b => b.Kind == "link").Select(b => b.Text)));
            if (n("date") != 3) bad.Add("dates " + string.Join("|", bits.Where(b => b.Kind == "date").Select(b => b.Text)));
            if (Find("Total: 1234567 units in 2026").Count != 0) bad.Add("plain numbers");
            DateTime nd;
            if (!LiveText.NumericDate("2026-12-31", out nd) || nd != new DateTime(2026, 12, 31) || !LiveText.NumericDate("12/24/2026", out nd) || nd != new DateTime(2026, 12, 24) || LiveText.NumericDate("Dec 31", out nd)) bad.Add("numeric date");
            if (Find("March 5, 2027").Count(b => b.Kind == "date") != 1) bad.Add("month day year");
            return bad.Count == 0 ? "PASS live text: emails, links, phone numbers and dates are told apart (and not found in plain numbers)" : "FAIL live text: " + string.Join("; ", bad);
        }
    }

    public class LiveText : Window
    {
        class Line { public string Text; public Rect Box; public Rectangle Mark; public bool On; }

        static readonly Color Blue = Color.FromRgb(0x3A, 0x8D, 0xFF);
        static Brush Frozen(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }
        static readonly Brush HiOff = Frozen(Color.FromArgb(55, 0x3A, 0x8D, 0xFF)), HiOn = Frozen(Color.FromArgb(120, 0x3A, 0x8D, 0xFF)), Edge = Frozen(Blue);
        readonly List<Line> lines = new List<Line>();
        readonly Canvas canvas = new Canvas();
        readonly Rectangle band = new Rectangle { Stroke = new SolidColorBrush(Blue), StrokeThickness = 1, Fill = new SolidColorBrush(Color.FromArgb(30, 0x3A, 0x8D, 0xFF)), Visibility = Visibility.Collapsed, IsHitTestVisible = false };
        readonly TextBlock hint = new TextBlock { FontFamily = Theme.Text, FontSize = 14, Foreground = Brushes.White };
        readonly Border hintPill = new Border { CornerRadius = new CornerRadius(12), Background = new SolidColorBrush(Color.FromArgb(225, 28, 28, 32)), Padding = new Thickness(14, 7, 14, 8), IsHitTestVisible = false };
        readonly Border bar = new Border { CornerRadius = new CornerRadius(14), Background = new SolidColorBrush(Color.FromArgb(235, 28, 28, 32)), Padding = new Thickness(8), Visibility = Visibility.Collapsed };
        readonly double k; // screen pixels per WPF unit
        Point start;
        bool pressed, dragging, closed;

        public static void Start()
        {
            var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            var shot = new System.Drawing.Bitmap(b.Width, b.Height, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            using (var g = System.Drawing.Graphics.FromImage(shot)) g.CopyFromScreen(b.Left, b.Top, 0, 0, b.Size); // before our window shows
            var w = new LiveText(shot);
            w.Show();
            Native.TakeForeground(new WindowInteropHelper(w).Handle); // (Glass may take the foreground: for Esc)
            w.Activate();
            w.Read(shot);
        }

        LiveText(System.Drawing.Bitmap shot)
        {
            WindowStyle = WindowStyle.None;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            Topmost = true;
            Left = 0; Top = 0;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;
            k = shot.Width / Width;
            Cursor = Cursors.Arrow;
            IntPtr hb = shot.GetHbitmap();
            try
            {
                BitmapSource bs = Imaging.CreateBitmapSourceFromHBitmap(hb, IntPtr.Zero, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                bs.Freeze();
                canvas.Background = new ImageBrush(bs);
            }
            finally { Native.DeleteObject(hb); }
            canvas.Children.Add(new Rectangle { Width = Width, Height = Height, Fill = new SolidColorBrush(Color.FromArgb(90, 0, 0, 0)), IsHitTestVisible = false });
            canvas.Children.Add(band);
            SetHint("Reading the screen…");
            hintPill.Child = hint;
            canvas.Children.Add(hintPill);
            bar.MaxWidth = Width * 0.8;
            bar.SizeChanged += (s, e) => { Canvas.SetLeft(bar, (Width - bar.ActualWidth) / 2); Canvas.SetTop(bar, Height - bar.ActualHeight - 48); };
            bar.MouseLeftButtonDown += (s, e) => e.Handled = true; // (a press on the bar is not a click on the screen)
            canvas.Children.Add(bar);
            Content = canvas;
            KeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) Close();
                else if (e.Key == Key.A && (Keyboard.Modifiers & ModifierKeys.Control) != 0) { foreach (Line l in lines) Mark(l, true); Bar(); }
                else if (e.Key == Key.C && (Keyboard.Modifiers & ModifierKeys.Control) != 0) CopyText(Text());
            };
            MouseLeftButtonDown += (s, e) => { start = e.GetPosition(canvas); pressed = true; dragging = false; CaptureMouse(); };
            MouseMove += (s, e) =>
            {
                Point p = e.GetPosition(canvas);
                if (!pressed) { Cursor = Over(p) != null ? Cursors.IBeam : Cursors.Arrow; return; }
                if (!dragging && (p - start).Length < 6) return;
                dragging = true;
                Rect r = new Rect(start, p);
                Canvas.SetLeft(band, r.Left); Canvas.SetTop(band, r.Top);
                band.Width = r.Width; band.Height = r.Height;
                band.Visibility = Visibility.Visible;
                bool keep = (Keyboard.Modifiers & (ModifierKeys.Control | ModifierKeys.Shift)) != 0;
                foreach (Line l in lines) { bool hit = l.Box.IntersectsWith(r); if (hit || !keep) Mark(l, hit || (keep && l.On)); }
            };
            MouseLeftButtonUp += (s, e) =>
            {
                if (!pressed) return;
                pressed = false;
                ReleaseMouseCapture();
                band.Visibility = Visibility.Collapsed;
                if (!dragging)
                {
                    Line l = Over(e.GetPosition(canvas));
                    if (l != null) Mark(l, !l.On);
                    else foreach (Line x in lines) Mark(x, false); // (a click on nothing puts the picks down)
                }
                Bar();
            };
            Closing += (s, e) => closed = true;
            Deactivated += (s, e) => { if (IsLoaded && !closed) Close(); }; // (not while it is already closing: that throws)
        }

        void SetHint(string t)
        {
            hint.Text = t;
            hintPill.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(hintPill, (Width - hintPill.DesiredSize.Width) / 2);
            Canvas.SetTop(hintPill, MenuBar.BarHeight + 14);
        }

        Line Over(Point p) { return lines.FirstOrDefault(l => l.Box.Contains(p)); }

        void Mark(Line l, bool on)
        {
            if (l.Mark.Fill != null && l.On == on) return; // (a drag asks for every line on every move)
            l.On = on;
            l.Mark.Fill = on ? HiOn : HiOff;
            l.Mark.Stroke = on ? Edge : null;
        }

        // The whole screen, read by Windows' OCR off the UI thread; the picture is copied out first, then the bitmap freed
        void Read(System.Drawing.Bitmap shot)
        {
            byte[] bgra;
            int w = shot.Width, h = shot.Height;
            var data = shot.LockBits(new System.Drawing.Rectangle(0, 0, w, h), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            bgra = new byte[w * h * 4];
            for (int y = 0; y < h; y++) System.Runtime.InteropServices.Marshal.Copy(data.Scan0 + y * data.Stride, bgra, y * w * 4, w * 4);
            shot.UnlockBits(data);
            shot.Dispose();
            OcrEngine engine = OcrEngine.TryCreateFromUserProfileLanguages();
            if (engine == null) { SetHint("Live Text needs a Windows language with text recognition (Settings > Language)"); return; }
            var writer = new global::Windows.Storage.Streams.DataWriter(); // the pixels as a WinRT buffer (no .NET bridge needed)
            writer.WriteBytes(bgra);
            SoftwareBitmap bmp = SoftwareBitmap.CreateCopyFromBuffer(writer.DetachBuffer(), BitmapPixelFormat.Bgra8, w, h, BitmapAlphaMode.Premultiplied);
            Action<string> fail = m => { if (!closed) SetHint(m); };
            WinRt.Then(engine.RecognizeAsync(bmp), result =>
            {
                bmp.Dispose(); // (its pixels are native memory the GC doesn't see: freed now, not at some later collection)
                if (closed) return;
                foreach (OcrLine ol in result.Lines)
                {
                    if (ol.Words.Count == 0 || ol.Text.Trim().Length == 0) continue;
                    double x0 = ol.Words.Min(x => x.BoundingRect.X), y0 = ol.Words.Min(x => x.BoundingRect.Y);
                    double x1 = ol.Words.Max(x => x.BoundingRect.X + x.BoundingRect.Width), y1 = ol.Words.Max(x => x.BoundingRect.Y + x.BoundingRect.Height);
                    var box = new Rect(x0 / k - 3, y0 / k - 2, (x1 - x0) / k + 6, (y1 - y0) / k + 4);
                    var mark = new Rectangle { Width = box.Width, Height = box.Height, RadiusX = 4, RadiusY = 4, IsHitTestVisible = false, StrokeThickness = 1.5 };
                    Canvas.SetLeft(mark, box.Left); Canvas.SetTop(mark, box.Top);
                    var line = new Line { Text = ol.Text, Box = box, Mark = mark };
                    Mark(line, false);
                    canvas.Children.Insert(canvas.Children.IndexOf(band), mark);
                    lines.Add(line);
                }
                if (lines.Count == 0) { SetHint("No text found on the screen  ·  Esc to close"); return; }
                SetHint("Click text to pick it  ·  drag over several  ·  Ctrl+A for all  ·  Esc to close");
                Bar();
            }, () => fail("Live Text couldn't read the screen"));
        }

        // ------------------------------------------------------------------ the bar

        string Text()
        {
            var picked = lines.Where(l => l.On).ToList();
            return string.Join("\r\n", (picked.Count > 0 ? picked : lines).Select(l => l.Text));
        }

        void Bar()
        {
            if (lines.Count == 0) { bar.Visibility = Visibility.Collapsed; return; }
            string text = Text();
            int n = lines.Count(l => l.On);
            var row = new WrapPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(Btn("", n > 0 ? "Copy" : "Copy all", () => CopyText(text)));
            row.Children.Add(Btn("", "Search", () => Web("https://www.google.com/search?q=" + Uri.EscapeDataString(Cut(text, 300)))));
            row.Children.Add(Btn("", "Translate", () => Web("https://translate.google.com/?sl=auto&tl=" + CultureInfo.CurrentUICulture.TwoLetterISOLanguageName + "&op=translate&text=" + Uri.EscapeDataString(Cut(text, 1500)))));
            // (the finds are for what you picked: over a whole screen they'd list every clock and number on it)
            foreach (TextBits.Bit bit in (n == 0 ? new List<TextBits.Bit>() : TextBits.Find(text)).GroupBy(b => b.Text).Select(g => g.First()).Take(4))
            {
                TextBits.Bit b = bit;
                string shortText = Cut(b.Text, 22);
                if (b.Kind == "email") row.Children.Add(Btn("", "Mail " + shortText, () => Web("mailto:" + b.Text)));
                else if (b.Kind == "link") row.Children.Add(Btn("", "Open " + shortText, () => Web(b.Text.StartsWith("http", StringComparison.OrdinalIgnoreCase) ? b.Text : "https://" + b.Text)));
                else if (b.Kind == "phone") row.Children.Add(Btn("", "Call " + shortText, () => Web("tel:" + new string(b.Text.Where(c => char.IsDigit(c) || c == '+').ToArray()))));
                else { string when = EventWhen(text, b); row.Children.Add(Btn("", "Add event" + (when == null ? "" : ": " + Cut(when, 40)), () => AddEvent(text, b))); }
                if (b.Kind != "date") row.Children.Add(Btn("", "Copy", () => CopyText(b.Text)));
            }
            bar.Child = row;
            bar.Visibility = Visibility.Visible;
            Canvas.SetLeft(bar, (Width - bar.ActualWidth) / 2);
            Canvas.SetTop(bar, Height - Math.Max(bar.ActualHeight, 52) - 48);
        }

        static Border Btn(string glyph, string label, Action act)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(new TextBlock { Text = glyph, FontFamily = Dropdown.Icons, FontSize = 14, Foreground = Brushes.White, VerticalAlignment = VerticalAlignment.Center });
            row.Children.Add(new TextBlock { Text = label, FontFamily = Theme.Text, FontSize = 13, Foreground = Brushes.White, Margin = new Thickness(7, 0, 0, 1), VerticalAlignment = VerticalAlignment.Center });
            Brush rest = new SolidColorBrush(Color.FromArgb(0x22, 255, 255, 255)), hover = new SolidColorBrush(Color.FromArgb(0x48, 255, 255, 255));
            var b = new Border { CornerRadius = new CornerRadius(9), Padding = new Thickness(11, 7, 11, 8), Margin = new Thickness(2), Background = rest, Cursor = Cursors.Hand, Child = row };
            b.MouseEnter += (s, e) => b.Background = hover;
            b.MouseLeave += (s, e) => b.Background = rest;
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { act(); } catch (Exception x) { Log.Write("live text: " + x.GetType().Name); } };
            return b;
        }

        static string Cut(string s, int n) { return s.Length <= n ? s : s.Substring(0, n - 1) + "…"; }

        void CopyText(string text)
        {
            try { Clipboard.SetText(text); } catch (Exception e) { Log.Write("live text: " + e.GetType().Name); return; }
            Close();
            Tell("Copied: " + Cut(text.Replace("\r\n", " "), 80));
        }

        void Web(string url)
        {
            Close();
            Catalog.Open(url);
        }

        // The line a date was in, read as a quick-add ("lunch fri 13 dec 1pm")
        static readonly Regex TimeAfter = new Regex(@"\G,?\s*(?:at\s+)?\d{1,2}(?::\d{2})?\s?(?:am|pm)\b", RegexOptions.IgnoreCase);

        static string EventSource(string text, TextBits.Bit b)
        {
            string line = text.Split('\n').Select(l => l.Trim()).FirstOrDefault(l => l.Contains(b.Text)) ?? b.Text;
            int end = line.IndexOf(b.Text, StringComparison.Ordinal) + b.Text.Length;
            Match t = TimeAfter.Match(line, end);
            string upTo = line.Substring(0, t.Success && t.Index == end ? end + t.Length : end); // ("Lunch Fri 13 Dec at 1pm", not what follows)
            if (upTo.Replace(b.Text, "").Count(char.IsLetter) < 3) upTo = line; // (the date comes first: the words after it are the title)
            return Cut(upTo, 80);
        }

        static readonly Regex Numeric = new Regex(@"^\d{4}-\d{2}-\d{2}$|^\d{1,2}[/.]\d{1,2}[/.]\d{2,4}$");

        // 2026-12-31, 31/12/2026 (your region's order first, then US month first): an all-day event; the quick-add words can't read numbers
        public static bool NumericDate(string t, out DateTime d)
        {
            d = DateTime.MinValue;
            if (!Numeric.IsMatch(t)) return false;
            return DateTime.TryParse(t, CultureInfo.CurrentCulture, DateTimeStyles.None, out d) || DateTime.TryParse(t, new CultureInfo("en-US"), DateTimeStyles.None, out d);
        }

        static bool Parse(string text, TextBits.Bit b, out string title, out DateTime start, out DateTime end, out bool allDay)
        {
            DateTime day;
            if (NumericDate(b.Text, out day))
            {
                title = EventSource(text, b).Replace(b.Text, "").Trim(' ', '-', ':', ',', '·');
                if (title.Length == 0) title = "Event";
                start = end = day.Date; allDay = true;
                return true;
            }
            string src = EventSource(text, b);
            if (!MonthMenu.QuickParse(src, DateTime.Now, DateTime.Today, out title, out start, out end, out allDay)
                && !MonthMenu.QuickParse("Event " + b.Text, DateTime.Now, DateTime.Today, out title, out start, out end, out allDay)) return false;
            string year = start.Year.ToString(); // (it reads "March 5, 2027" right but leaves the year in the title)
            if (b.Text.Contains(year)) title = title.Replace(year, "").Trim(' ', ',', '-');
            if (title.Length == 0) title = "Event";
            return true;
        }

        // What the event would be, for the button ("Lunch · Fri 13 Dec 13:00"); null when it can't be read
        static string EventWhen(string text, TextBits.Bit b)
        {
            string title; DateTime start, end; bool allDay;
            if (!Parse(text, b, out title, out start, out end, out allDay)) return null;
            var c = CultureInfo.CurrentCulture;
            return title + " · " + start.ToString("ddd d MMM", c) + (allDay ? "" : " " + start.ToString("t", c));
        }

        void AddEvent(string text, TextBits.Bit b)
        {
            string title; DateTime start, end; bool allDay;
            if (!Parse(text, b, out title, out start, out end, out allDay)) { SetHint("Couldn't read a date and time there"); return; }
            Close();
            if (!GoogleCalendar.Ready) { Tell("Connect Google Calendar in Settings to add events"); SettingsWindow.Open("Calendar"); return; }
            GoogleCalendar.AddEvent(title, start, allDay ? start : end, allDay, err =>
            {
                if (err == null && !allDay) Calendar.Added(new Calendar.Event { Uid = "glass-" + Guid.NewGuid().ToString("N"), Title = title, Start = start, End = end });
                Tell(err ?? "Added to Google Calendar: " + title);
            });
        }

        static void Tell(string body) { Banner.Pop(new Note { App = "Live Text", Title = "Live Text", Body = body, When = DateTime.Now }); }
    }
}
