// Reminders widget: Glass's own to-do list on the desktop (kept on this laptop only, no account). Click the circle
// to tick one off; "New Reminder" (or a click on the card) asks for the text, with an optional time at the end
// ("call mom at 5pm", "in 20 min", "tomorrow 9am", "at 17:30"); when it's due a glass banner shows.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class Reminder
    {
        public string Text;
        public DateTime Due = DateTime.MinValue; // MinValue: no time
        public bool Told;                        // its banner has shown
    }

    // The reminders and their due check: runs from Glass's start, so a reminder still shows with the widget off
    public static class ReminderClock
    {
        public static readonly List<Reminder> List = Load();
        public static event Action Checked; // after each check (UI thread): the widget's labels move on
        static DispatcherTimer tick;

        public static void Start()
        {
            if (tick != null) return;
            tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(20) };
            tick.Tick += (s, e) => Due();
            tick.Start();
        }

        // ---------------------------------------------------------- stored as text~dueTicks~told|… in glass-settings

        static List<Reminder> Load()
        {
            var l = new List<Reminder>();
            foreach (string part in Settings.Get("reminders", "").Split('|'))
            {
                string[] f = part.Split('~');
                long ticks;
                if (f.Length == 3 && long.TryParse(f[1], out ticks)) l.Add(new Reminder { Text = Uri.UnescapeDataString(f[0]), Due = new DateTime(ticks), Told = f[2] == "1" });
            }
            return l;
        }

        public static void Save() { Settings.Set("reminders", string.Join("|", List.Select(r => Enc(r.Text) + "~" + r.Due.Ticks + "~" + (r.Told ? "1" : "0")))); }

        // The text with the separators escaped ("~" isn't escaped by EscapeDataString: "Buy milk ~2L" got lost on reload)
        public static string Enc(string text) { return Uri.EscapeDataString(text).Replace("~", "%7E"); }

        static void Due()
        {
            if (Glass.Focus.Held() == null) // playing / sharing: the reminder shows once you're out of it
            {
                bool changed = false;
                foreach (Reminder r in List.Where(r => !r.Told && r.Due != DateTime.MinValue && r.Due <= DateTime.Now))
                {
                    r.Told = changed = true;
                    if (!Notify.Dnd) Banner.Pop(new Note { App = "Reminders", Title = r.Text, Body = "Reminder · " + r.Due.ToString("t", CultureInfo.CurrentCulture), When = DateTime.Now });
                }
                if (changed) Save();
            }
            Action c = Checked;
            if (c != null) c();
        }
    }

    public class RemindersWidget : WidgetWindow
    {
        public override string Key { get { return "reminders"; } }
        protected override void OnClick() { Ask(); }
        protected override List<GlassMenu.Row> MenuRows() { return new List<GlassMenu.Row> { new GlassMenu.Row("New Reminder…", Ask) }; }
        static readonly Brush Orange = Freeze(new SolidColorBrush(Color.FromRgb(255, 159, 10)));
        static readonly Brush Late = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        readonly List<Reminder> list = ReminderClock.List;

        public RemindersWidget()
        {
            ReminderClock.Start(); // (already running from Glass's start; here too so the widget never depends on it)
            ReminderClock.Checked += Relabel; Unhook(() => ReminderClock.Checked -= Relabel); // labels ("Today", "Tomorrow") and overdue colours move on
            Build();
        }

        // What the rows say; the widget is rebuilt only when that changes
        string shown;
        string Shown() { return string.Join("|", list.Select(r => r.Text + "~" + r.Told + "~" + (r.Due == DateTime.MinValue ? "" : When(r.Due) + (r.Due <= DateTime.Now)))); }
        void Relabel() { if (Shown() != shown) Build(); }

        // v3: an orange header with the count, tick circles, "+ New". Rows keep their reminder as Tag, so a ticked one
        // leaving lets the others glide up (FLIP, Flip.cs) instead of jumping
        void Build()
        {
            shown = Shown();
            Body.Children.Clear();
            var head = new DockPanel { Margin = new Thickness(0, -2, 0, 8), Tag = "head" };
            var count = Text(list.Count.ToString(CultureInfo.CurrentCulture), 22, Orange, FontWeights.Bold);
            count.Margin = new Thickness(0, -4, 0, -4);
            DockPanel.SetDock(count, System.Windows.Controls.Dock.Right);
            head.Children.Add(count);
            head.Children.Add(Text("Reminders", 15, Orange, FontWeights.Bold));
            Body.Children.Add(head);
            foreach (Reminder r in list.OrderBy(r => r.Due == DateTime.MinValue ? DateTime.MaxValue : r.Due).Take(8)) Body.Children.Add(Row(r));
            if (list.Count > 8) { var more = Text("+" + (list.Count - 8) + " more", 12, Theme.Secondary, FontWeights.Normal); more.Tag = "more"; Body.Children.Add(more); }
            var add = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, list.Count > 0 ? 4 : 0, 0, 0), Background = Brushes.Transparent, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Left, Tag = "add" };
            add.Children.Add(Glyph("\uE710", 12, Orange));
            var t = Text("New", 13, Orange, FontWeights.SemiBold);
            t.Margin = new Thickness(7, 0, 0, 0);
            add.Children.Add(t);
            add.MouseLeftButtonDown += (s, e) => { e.Handled = true; Ask(); };
            Body.Children.Add(add);
        }

        IEnumerable<FrameworkElement> Parts() { return Body.Children.OfType<FrameworkElement>().Where(x => x.Tag != null); }

        // Gone from the list: the rest glide to their new places
        void Drop(Reminder r)
        {
            var before = Flip.Places(Body, Parts());
            list.Remove(r);
            ReminderClock.Save();
            Build();
            if (Motion.On("widgets")) Flip.Glide(Body, Parts(), before, Motion.Ms("widgets", 300), false);
        }

        FrameworkElement Row(Reminder r)
        {
            // the tick circle: a ring; ticked, an orange disc grows in with a white tick
            var circle = new Grid { Width = 18, Height = 18, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 1, 10, 0), Cursor = Cursors.Hand, Background = Brushes.Transparent };
            circle.Children.Add(new Ellipse { Stroke = Theme.Secondary, StrokeThickness = 1.5 });
            var disc = new Grid { Opacity = 0, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(0.4, 0.4) };
            disc.Children.Add(new Ellipse { Fill = Orange });
            var tick = Glyph("\uE73E", 10, Brushes.White);
            tick.HorizontalAlignment = HorizontalAlignment.Center;
            disc.Children.Add(tick);
            circle.Children.Add(disc);
            var text = new StackPanel();
            var title = Text(r.Text, 13.5, Theme.Primary, FontWeights.Normal);
            title.TextWrapping = TextWrapping.Wrap;
            title.MaxHeight = 38;
            text.Children.Add(title);
            if (r.Due != DateTime.MinValue) text.Children.Add(Text(When(r.Due), 11.5, r.Due <= DateTime.Now ? Late : Theme.Secondary, FontWeights.Normal));
            var row = new DockPanel { Margin = new Thickness(0, 0, 0, 8), Tag = r };
            DockPanel.SetDock(circle, System.Windows.Controls.Dock.Left);
            row.Children.Add(circle);
            row.Children.Add(text);
            // Tick it off: the circle fills, then it leaves the list
            bool ticked = false;
            circle.MouseLeftButtonDown += (s, e) =>
            {
                e.Handled = true;
                if (ticked) return;
                ticked = true;
                title.Foreground = Theme.Secondary;
                int ms = Motion.On("widgets") ? Motion.Ms("widgets", 260) : 0;
                if (ms > 0)
                {
                    var grow = new DoubleAnimation(0.4, 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new BackEase { Amplitude = 0.5, EasingMode = EasingMode.EaseOut } };
                    ((ScaleTransform)disc.RenderTransform).BeginAnimation(ScaleTransform.ScaleXProperty, grow);
                    ((ScaleTransform)disc.RenderTransform).BeginAnimation(ScaleTransform.ScaleYProperty, grow);
                    disc.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(ms * 0.6)));
                }
                else { disc.Opacity = 1; disc.RenderTransform = null; }
                // a moment to see it ticked, then the row fades and the rest glide up
                var later = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(650) };
                later.Tick += (s2, e2) =>
                {
                    later.Stop();
                    if (ms <= 0) { Drop(r); return; }
                    var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(160));
                    fade.Completed += (s3, e3) => Drop(r);
                    row.BeginAnimation(OpacityProperty, fade);
                };
                later.Start();
            };
            row.MouseRightButtonUp += (s, e) =>
            {
                e.Handled = true;
                MenuAtCursor(new List<GlassMenu.Row> { new GlassMenu.Row("Delete", () => Drop(r)), new GlassMenu.Row("New Reminder…", Ask) });
            };
            return row;
        }

        static string When(DateTime d)
        {
            if (d.Date == DateTime.Today) return "Today, " + d.ToString("t", CultureInfo.CurrentCulture);
            if (d.Date == DateTime.Today.AddDays(1)) return "Tomorrow, " + d.ToString("t", CultureInfo.CurrentCulture);
            return d.ToString("ddd d MMM, ", CultureInfo.CurrentCulture) + d.ToString("t", CultureInfo.CurrentCulture); // (inside a longer format "t" is the AM/PM letter)
        }

        void Ask()
        {
            new TextPrompt("New reminder", "Enter saves, Esc cancels. Add a time at the end if you like: \"at 5pm\", \"in 20 min\", \"tomorrow 9am\".", text =>
            {
                Reminder r = Parse(text, DateTime.Now);
                if (r.Text.Length == 0) return;
                list.Add(r);
                ReminderClock.Save();
                Build();
            }).Show();
        }

        // "text [in N min|hours] | [tomorrow] [at] H[:MM][am|pm]"; a time already past today means tomorrow.
        // [0-9], not \d: \d also takes Arabic-Indic digits, which int.Parse throws on
        public static Reminder Parse(string s, DateTime now)
        {
            s = s.Trim();
            Match m = Regex.Match(s, @"^(.*?)\s+in\s+([0-9]{1,6})\s*(m|min|mins|minute|minutes|h|hr|hrs|hour|hours)$", RegexOptions.IgnoreCase);
            if (m.Success)
            {
                int n = int.Parse(m.Groups[2].Value);
                return new Reminder { Text = m.Groups[1].Value, Due = m.Groups[3].Value.StartsWith("h", StringComparison.OrdinalIgnoreCase) ? now.AddHours(n) : now.AddMinutes(n) };
            }
            m = Regex.Match(s, @"^(.*?)\s+(tomorrow\s+)?(at\s+)?([0-9]{1,2})(?::([0-9]{2}))?\s*(am|pm)?$", RegexOptions.IgnoreCase);
            if (m.Success && (m.Groups[3].Success || m.Groups[5].Success || m.Groups[6].Success))
            {
                int h = int.Parse(m.Groups[4].Value), min = m.Groups[5].Success ? int.Parse(m.Groups[5].Value) : 0;
                string ampm = m.Groups[6].Value.ToLowerInvariant();
                if (ampm == "pm" && h < 12) h += 12;
                if (ampm == "am" && h == 12) h = 0;
                if (h < 24 && min < 60)
                {
                    DateTime due = now.Date.AddHours(h).AddMinutes(min);
                    if (m.Groups[2].Success || due <= now) due = due.AddDays(1);
                    return new Reminder { Text = m.Groups[1].Value, Due = due };
                }
            }
            m = Regex.Match(s, @"^(.*?)\s+tomorrow$", RegexOptions.IgnoreCase);
            if (m.Success) return new Reminder { Text = m.Groups[1].Value, Due = now.Date.AddDays(1).AddHours(9) };
            return new Reminder { Text = s };
        }

        // --shot self-check for Parse
        public static string ParseCheck()
        {
            var now = new DateTime(2026, 12, 3, 20, 0, 0);
            Reminder a = Parse("call mom at 5pm", now), b = Parse("stretch in 20 min", now), c = Parse("buy 2", now), d = Parse("gym tomorrow 9am", now), e = Parse("pay rent 21:30", now);
            bool ok = a.Text == "call mom" && a.Due == new DateTime(2026, 12, 4, 17, 0, 0) && b.Text == "stretch" && b.Due == now.AddMinutes(20)
                && c.Text == "buy 2" && c.Due == DateTime.MinValue && d.Text == "gym" && d.Due == new DateTime(2026, 12, 4, 9, 0, 0)
                && e.Text == "pay rent" && e.Due == new DateTime(2026, 12, 3, 21, 30, 0)
                && !ReminderClock.Enc("milk ~2L | eggs").Contains("~") && !ReminderClock.Enc("milk ~2L | eggs").Contains("|") && Uri.UnescapeDataString(ReminderClock.Enc("milk ~2L | eggs")) == "milk ~2L | eggs"
                && Parse("x in 99999999999 min", now).Due == DateTime.MinValue
                && Parse("call in ٥ min", now).Due == DateTime.MinValue; // (Arabic-Indic 5: kept as text, no crash)
            DateTime later = DateTime.Today.AddDays(3).AddHours(17);
            ok &= When(later).EndsWith(", " + later.ToString("t", CultureInfo.CurrentCulture)); // (the time, not the AM/PM letter)
            return (ok ? "PASS" : "FAIL") + " reminders time check";
        }
    }

    // A small glass box asking for one line of text (a reminder, the calendar link)
    public class TextPrompt : GlassWindow
    {
        readonly TextBox box = new TextBox();
        bool done;

        void Finish() { if (done) return; done = true; Close(); }

        public TextPrompt(string title, string hint, Action<string> save)
        {
            Topmost = true;
            GlassWidth = 380;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            col.Children.Add(new TextBlock { Text = title, FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, Margin = new Thickness(0, 0, 0, 10) });
            box.FontFamily = Theme.Text; box.FontSize = 15; box.Foreground = Theme.Primary; box.CaretBrush = Theme.Primary;
            box.Background = Theme.Fill; box.BorderBrush = Theme.Faint; box.Padding = new Thickness(8, 5, 8, 6);
            col.Children.Add(box);
            col.Children.Add(new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 8, 0, 0), TextWrapping = TextWrapping.Wrap,
                Text = hint });
            Root.Children.Add(col);
            Loaded += (s, e) =>
            {
                Native.TakeForeground(Handle); // Alt tap: a click on a widget doesn't make Glass the front app
                Activate();
                Keyboard.Focus(box);
                SpringIn(0.95);
            };
            Deactivated += (s, e) => Finish();
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == System.Windows.Input.Key.Escape) Finish();
                if (e.Key != System.Windows.Input.Key.Enter || box.Text.Trim().Length == 0) return;
                save(box.Text);
                Finish();
            };
        }
    }
}
