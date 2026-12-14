// The drop-down under the menu bar's date (like Itsycal): a month (or one week) with blue dots on days that have events
// (your Google calendars) and today in red, ‹ Today › to move around, today's events with a colour bar per calendar and
// "in 40 min" countdowns (hover: the place, and Join for a Meet / Zoom / Teams link), the world clocks you chose, and a
// quick-add field that reads plain words ("lunch fri 1pm", "call mom tomorrow 6") and shows what it understood before saving.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows.Input;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public static class MonthMenu
    {
        static readonly Brush Red = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
        static readonly Brush Blue = Freeze(new SolidColorBrush(Color.FromRgb(10, 132, 255)));
        static readonly Brush JoinBlue = Freeze(new SolidColorBrush(Color.FromRgb(0, 99, 205)));
        static readonly Brush[] Bars =
        {
            Blue, Freeze(new SolidColorBrush(Color.FromRgb(52, 199, 89))), Freeze(new SolidColorBrush(Color.FromRgb(255, 159, 10))),
            Freeze(new SolidColorBrush(Color.FromRgb(191, 90, 242))), Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58))), Freeze(new SolidColorBrush(Color.FromRgb(100, 210, 255)))
        };
        static Brush Freeze(Brush b) { b.Freeze(); return b; }

        // The calendar each event came from (the order of your connected links); one added from Glass: blue
        static Brush BarColour(int cal) { return cal < 0 ? Blue : Bars[cal % Bars.Length]; }

        // A clicked day (MinValue: none) in the open panel: its events replace the Today list
        static DateTime picked;
        static bool dayView;
        static DateTime view; // the month shown (week view: a day of the week shown)
        static Dropdown pickedIn;
        static string status; // the last add's result
        static string draft = ""; // what's typed in the quick-add field, kept while the panel redraws

        public static void Fill(Dropdown d)
        {
            if (d != pickedIn) { pickedIn = d; picked = DateTime.MinValue; dayView = false; view = DateTime.Today; status = null; draft = ""; } // (a fresh panel opens on this month)
            bool week = Settings.On("cal_week", false);
            DateTime today = DateTime.Today, now = DateTime.Now;
            if (dayView) { FillDay(d, picked, now); return; }
            var fmt = CultureInfo.CurrentCulture.DateTimeFormat;
            d.Add(Dropdown.Header(Title(view, week, CultureInfo.CurrentCulture), Nav(d, week)));
            DateTime from = week ? WeekStart(view, fmt.FirstDayOfWeek) : new DateTime(view.Year, view.Month, 1);
            DateTime to = week ? from.AddDays(7) : from.AddMonths(1);
            var busy = Calendar.Between(from, to).Select(e => e.Start.Date).ToLookup(x => x);
            var grid = new UniformGrid { Columns = 7, Margin = new Thickness(10, 2, 10, 6) };
            for (int i = 0; i < 7; i++)
            {
                var t = Dropdown.Text(fmt.GetShortestDayName((DayOfWeek)(((int)fmt.FirstDayOfWeek + i) % 7)).Substring(0, 1), 11, Theme.Secondary, true);
                t.HorizontalAlignment = HorizontalAlignment.Center;
                grid.Children.Add(t);
            }
            if (!week) for (int i = 0; i < ((int)from.DayOfWeek - (int)fmt.FirstDayOfWeek + 7) % 7; i++) grid.Children.Add(new Border());
            for (DateTime date = from; date < to; date = date.AddDays(1)) grid.Children.Add(Cell(d, date, today, busy.Contains(date)));
            d.Add(grid);
            d.Add(Dropdown.Line());
            if (Calendar.Urls.Count == 0) d.Add(Dropdown.Info("Connect Google Calendar in Glass Settings to see your events here"));
            else if (picked != DateTime.MinValue)
            {
                d.Add(Dropdown.Section(picked.ToString("dddd d MMMM", CultureInfo.CurrentCulture)));
                List<Calendar.Event> day = Calendar.Between(picked, picked.AddDays(1));
                if (day.Count == 0) d.Add(Dropdown.Info("No events"));
                foreach (Calendar.Event e in day) d.Add(EventRow(e, now, false));
            }
            else
            {
                d.Add(Dropdown.Section("Today"));
                List<Calendar.Event> list = Calendar.Between(today, today.AddDays(1));
                if (list.Count == 0) d.Add(Dropdown.Info("Nothing today"));
                foreach (Calendar.Event e in list) d.Add(EventRow(e, now, false));
                List<Calendar.Event> soon = Calendar.Between(today.AddDays(1), today.AddDays(6)).Take(4).ToList();
                if (soon.Count > 0) d.Add(Dropdown.Section("Coming up"));
                foreach (Calendar.Event e in soon) d.Add(EventRow(e, now, true));
            }
            if (picked != DateTime.MinValue) d.Add(Btn("Open day", () => { dayView = true; d.Rebuild(); }));
            string clocks = Clocks(DateTime.UtcNow, TimeZoneInfo.Local);
            if (clocks != null) { d.Add(Dropdown.Line()); d.Add(Dropdown.Info(clocks)); }
            d.Add(Dropdown.Line());
            QuickAdd(d, picked != DateTime.MinValue ? picked : today);
        }

        static void FillDay(Dropdown d, DateTime date, DateTime now)
        {
            var nav = new StackPanel { Orientation = Orientation.Horizontal };
            nav.Children.Add(Btn(Settings.On("cal_week", false) ? "Week" : "Month", () => { dayView = false; d.Rebuild(); }));
            nav.Children.Add(Btn("‹", () => { view = picked = date.AddDays(-1); d.Rebuild(); }));
            nav.Children.Add(Btn("›", () => { view = picked = date.AddDays(1); d.Rebuild(); }));
            d.Add(Dropdown.Header(date.ToString("ddd d MMM", CultureInfo.CurrentCulture), nav));
            if (Calendar.Urls.Count == 0) d.Add(Dropdown.Info("Connect Google Calendar in Glass Settings to see your events here"));
            var events = Calendar.Between(date, date.AddDays(1)).OrderBy(e => e.Start).ToList();
            var timed = events.Where(e => e.Start != e.Start.Date || e.End < e.Start.AddDays(1)).ToList();
            foreach (var e in events.Except(timed)) d.Add(EventRow(e, now, false));
            DateTime end = date.AddDays(1);
            DateTime free = timed.Count == 0 || timed[0].Start >= date.AddHours(9) ? date.AddHours(9) : date;
            foreach (var e in timed)
            {
                if (e.Start > free && e.Start - free >= TimeSpan.FromMinutes(30))
                    d.Add(Dropdown.Info("Free " + DayRange(free, e.Start)));
                d.Add(EventRow(e, now, false));
                if (e.End > free) free = e.End;
            }
            DateTime evening = timed.Count > 0 && timed[timed.Count - 1].Start >= date.AddHours(18) ? end : date.AddHours(18);
            if (evening > free && evening - free >= TimeSpan.FromMinutes(30))
                d.Add(Dropdown.Info("Free " + DayRange(free, evening)));
            d.Add(Dropdown.Line());
            QuickAdd(d, date);
        }

        static string DayRange(DateTime start, DateTime end)
        {
            return start.ToString("t", CultureInfo.CurrentCulture) + " – " + end.ToString("t", CultureInfo.CurrentCulture);
        }

        // ---- the month / week grid and its controls
        public static DateTime WeekStart(DateTime day, DayOfWeek first) { return day.Date.AddDays(-(((int)day.DayOfWeek - (int)first + 7) % 7)); }

        public static string Title(DateTime view, bool week, CultureInfo c)
        {
            if (!week) return view.ToString("MMMM yyyy", c);
            DateTime a = WeekStart(view, c.DateTimeFormat.FirstDayOfWeek), b = a.AddDays(6);
            return a.Month == b.Month ? a.Day + " – " + b.ToString("d MMM yyyy", c) : a.ToString("d MMM", c) + " – " + b.ToString("d MMM yyyy", c);
        }

        static FrameworkElement Nav(Dropdown d, bool week)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(Btn(week ? "Month" : "Week", () => { Settings.Set("cal_week", week ? "0" : "1"); d.Rebuild(); }));
            row.Children.Add(Btn("‹", () => { view = week ? view.AddDays(-7) : view.AddMonths(-1); d.Rebuild(); }));
            row.Children.Add(Btn("Today", () => { view = DateTime.Today; d.Rebuild(); }));
            row.Children.Add(Btn("›", () => { view = week ? view.AddDays(7) : view.AddMonths(1); d.Rebuild(); }));
            return row;
        }

        static Border Btn(string text, Action run)
        {
            Border b = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(7, 1, 7, 2), Cursor = Cursors.Hand, Background = Brushes.Transparent, Child = Dropdown.Text(text, 12.5, Theme.Primary, false) }, Brushes.Transparent);
            b.Focusable = true;
            System.Windows.Automation.AutomationProperties.SetName(b, text == "‹" ? "Previous" : text == "›" ? "Next" : text);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; run(); };
            b.KeyDown += (s, e) => { if (e.Key == Key.Space || e.Key == Key.Enter) { e.Handled = true; run(); } };
            return b;
        }

        static FrameworkElement Cell(Dropdown d, DateTime date, DateTime today, bool hasEvents)
        {
            bool now = date == today;
            var cell = new Grid { Height = 30, Background = Brushes.Transparent, Focusable = true };
            System.Windows.Automation.AutomationProperties.SetName(cell, date.ToString("D", CultureInfo.CurrentCulture));
            if (now) cell.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Red, Margin = new Thickness(0, 0, 0, 4) });
            else if (date == picked) cell.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Theme.FillHover, Margin = new Thickness(0, 0, 0, 4) });
            Action select = () => { picked = picked == date ? DateTime.MinValue : date; status = null; d.Rebuild(); };
            cell.MouseLeftButtonUp += (s, e) => select();
            cell.KeyDown += (s, e) => { if (e.Key == Key.Space || e.Key == Key.Enter) { e.Handled = true; select(); } }; // (again: back to Today)
            var n = Dropdown.Text(date.Day.ToString(), 12.5, now ? Brushes.White : Theme.Primary, now);
            n.HorizontalAlignment = HorizontalAlignment.Center; n.VerticalAlignment = VerticalAlignment.Center; n.Margin = new Thickness(0, 0, 0, 4);
            cell.Children.Add(n);
            if (hasEvents)
                cell.Children.Add(new Ellipse { Width = 4, Height = 4, Fill = Blue, VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 1) });
            return cell;
        }

        // ---- one event: a colour bar for its calendar, the title, "10:00 – 11:00 · in 40 min"; on hover its place and a Join button
        static FrameworkElement EventRow(Calendar.Event e, DateTime now, bool withDay)
        {
            bool allDay = e.Start == e.Start.Date && e.End >= e.Start.AddDays(1);
            string when = allDay ? "All day" : e.Start.ToString("t", CultureInfo.CurrentCulture) + " – " + e.End.ToString("t", CultureInfo.CurrentCulture);
            string cd = allDay ? "" : Countdown(e.Start, e.End, now);
            if (withDay) when = e.Start.ToString("ddd", CultureInfo.CurrentCulture) + "  " + when;
            if (cd.Length > 0) when += "  ·  " + cd;
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(e.Title, 13, Theme.Primary, false));
            text.Children.Add(Dropdown.Text(when, 11.5, Theme.Secondary, false));
            TextBlock place = null;
            if (!string.IsNullOrEmpty(e.Location))
            {
                place = Dropdown.Text(e.Location, 11.5, Theme.Secondary, false);
                place.Opacity = 0; // (shown on hover: the space is kept, so nothing moves)
                text.Children.Add(place);
            }
            var line = new DockPanel { LastChildFill = true };
            var bar = new Border { Width = 3, CornerRadius = new CornerRadius(1.5), Background = BarColour(e.Cal), Margin = new Thickness(0, 2, 9, 2) };
            DockPanel.SetDock(bar, System.Windows.Controls.Dock.Left);
            line.Children.Add(bar);
            Border join = null;
            string link = e.Link;
            if (link != null)
            {
                join = new Border { CornerRadius = new CornerRadius(11), Padding = new Thickness(11, 3, 11, 4), Background = JoinBlue, VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Hand, Focusable = true, Opacity = 0, Child = Dropdown.Text("Join", 12, Brushes.White, true) };
                Action open = () => { Dropdown.CloseAll(); Catalog.Open(link); };
                System.Windows.Automation.AutomationProperties.SetName(join, "Join event");
                join.MouseLeftButtonUp += (s, ev) => { ev.Handled = true; open(); };
                join.KeyDown += (s, ev) => { if (ev.Key == Key.Space || ev.Key == Key.Enter) { ev.Handled = true; open(); } };
                join.GotKeyboardFocus += (s, ev) => GlassWindow.Fade(join, 1, 100);
                join.LostKeyboardFocus += (s, ev) => { if (!join.IsMouseOver) GlassWindow.Fade(join, 0, 120); };
                DockPanel.SetDock(join, System.Windows.Controls.Dock.Right);
                line.Children.Add(join);
            }
            line.Children.Add(text);
            Border host = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(6, 3, 6, 3), Margin = new Thickness(6, 1, 6, 1), Background = Brushes.Transparent, Child = line, Opacity = e.End < now && !allDay ? 0.5 : 1 }, Brushes.Transparent);
            host.MouseEnter += (s, ev) => { if (place != null) GlassWindow.Fade(place, 1, 120); if (join != null) GlassWindow.Fade(join, 1, 120); };
            host.MouseLeave += (s, ev) => { if (place != null) GlassWindow.Fade(place, 0, 180); if (join != null && !join.IsKeyboardFocusWithin) GlassWindow.Fade(join, 0, 180); };
            if (link != null) { host.Cursor = Cursors.Hand; host.MouseLeftButtonUp += (s, ev) => { Dropdown.CloseAll(); Catalog.Open(link); }; }
            return host;
        }

        static bool adding;

        public static string Countdown(DateTime start, DateTime end, DateTime now)
        {
            if (end <= now) return "ended";
            if (start <= now) return "now";
            double m = (start - now).TotalMinutes;
            if (m < 60) return Calendar.InMin(m);
            if (m >= 24 * 60) return "";
            int h = (int)(m / 60), min = (int)Math.Round(m - h * 60);
            if (min == 60) { h++; min = 0; }
            return "in " + h + " h" + (min > 0 ? " " + min + " min" : "");
        }

        static readonly Regex DurWord = new Regex(@"^(\d{1,3})(m|min|mins|h|hr|hrs)$", RegexOptions.IgnoreCase);

        // ---- world clocks: the cities of the World Clock widget that are on another time than here
        static string Clocks(DateTime utcNow, TimeZoneInfo local)
        {
            DateTime here = TimeZoneInfo.ConvertTimeFromUtc(utcNow, local);
            var parts = new List<string>();
            foreach (string city in WorldClockWidget.Chosen())
            {
                try
                {
                    string id = WorldClockWidget.Zone(city);
                    if (id == null) continue;
                    TimeZoneInfo z = TimeZoneInfo.FindSystemTimeZoneById(id);
                    if (z.GetUtcOffset(utcNow) == local.GetUtcOffset(utcNow)) continue;
                    parts.Add(ClockText(city, TimeZoneInfo.ConvertTimeFromUtc(utcNow, z), here));
                }
                catch (Exception) { }
                if (parts.Count == 3) break;
            }
            return parts.Count == 0 ? null : string.Join("  ·  ", parts);
        }

        public static string ClockText(string city, DateTime there, DateTime here)
        {
            return city + " " + there.ToString("t", CultureInfo.CurrentCulture) + (there.Date > here.Date ? " +1" : there.Date < here.Date ? " −1" : "");
        }

        // ---- quick add: "lunch fri 1pm", straight into Google Calendar, with what it understood shown first
        static void QuickAdd(Dropdown d, DateTime baseDay)
        {
            if (!GoogleCalendar.Ready)
            {
                d.Add(Dropdown.Row("\uE787", "Add events…", "Set up", false, () => { Dropdown.CloseAll(); SettingsWindow.Open("Calendar"); }));
                return;
            }
            TextBox box = Box("Quick add: lunch fri 1pm");
            box.Text = draft;
            TextBlock preview = Dropdown.Text("", 12, Theme.Secondary, false);
            preview.Margin = new Thickness(12, 0, 12, 4);
            Action refresh = () => preview.Text = Preview(box.Text, DateTime.Now, baseDay);
            box.TextChanged += (s, e) => { draft = box.Text; refresh(); };
            refresh();
            Action add = () =>
            {
                string title; DateTime start, end; bool allDay;
                if (!QuickParse(box.Text, DateTime.Now, baseDay, out title, out start, out end, out allDay)) { status = "Add what, and when? Try: lunch fri 1pm"; d.Rebuild(); return; }
                if (adding) return; // (Enter twice, or Enter then the row, on a slow network: one event, not two)
                adding = true;
                status = "Adding…"; d.Rebuild();
                GoogleCalendar.AddEvent(title, start, allDay ? start : end, allDay, err => // (all day: Google's call takes the last day itself)
                {
                    adding = false;
                    // (not an all-day one: it showed as a 24-hour timed event; it arrives with the next calendar read)
                    if (err == null && !allDay) Calendar.Added(new Calendar.Event { Uid = "glass-" + Guid.NewGuid().ToString("N"), Title = title, Start = start, End = end });
                    status = err ?? "Added to Google Calendar";
                    if (err == null) draft = "";
                    if (d.IsLoaded) d.Rebuild();
                });
            };
            box.KeyDown += (s, e) => { if (e.Key == Key.Enter) { e.Handled = true; add(); } };
            d.Add(box);
            d.Add(preview);
            d.Add(Dropdown.Row("", "Add to Google Calendar", null, false, add));
            if (status != null) d.Add(Dropdown.Info(status));
            box.Loaded += (s, e) => { if (status == null) box.Focus(); };
        }

        static string Preview(string text, DateTime now, DateTime baseDay)
        {
            if (text.Trim().Length == 0) return "e.g. lunch fri 1pm · call mom tomorrow 6";
            string title; DateTime start, end; bool allDay;
            if (!QuickParse(text, now, baseDay, out title, out start, out end, out allDay)) return "Needs a title, e.g. lunch fri 1pm";
            var c = CultureInfo.CurrentCulture;
            return title + "  ·  " + start.ToString("ddd d MMM", c) + "  ·  " + (allDay ? "all day" : start.ToString("t", c) + " – " + end.ToString("t", c));
        }

        static TextBox Box(string hint)
        {
            var b = new TextBox { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Primary, CaretBrush = Theme.Primary, Background = Theme.Fill, BorderBrush = Theme.Faint,
                                  Padding = new Thickness(8, 4, 8, 5), Margin = new Thickness(10, 3, 10, 3) };
            // the hint shown inside the box while it's empty
            var tip = new VisualBrush(new TextBlock { Text = hint, FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, Margin = new Thickness(9, 4, 0, 0) })
                { Stretch = Stretch.None, AlignmentX = AlignmentX.Left, AlignmentY = AlignmentY.Center };
            Brush fill = b.Background;
            Action show = () => b.Background = b.Text.Length == 0 ? (Brush)tip : fill;
            b.TextChanged += (s, e) => show();
            show();
            return b;
        }

        // ---------------------------------------------------------------- reading what was typed

        static readonly string[] DayNames = { "sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday" };
        static readonly string[] MonthNames = { "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december" };
        static readonly Regex Range = new Regex(@"^\d{1,2}(:\d{2})?(am|pm|a|p)?[-–]\d{1,2}(:\d{2})?(am|pm|a|p)?$", RegexOptions.IgnoreCase);
        static readonly Regex ClockTok = new Regex(@"^(\d{1,2}(:\d{2})?(am|pm|a|p)|\d{1,2}:\d{2})$", RegexOptions.IgnoreCase);
        static readonly Regex Ordinal = new Regex(@"^(\d{1,2})(st|nd|rd|th)?$", RegexOptions.IgnoreCase);

        static int DayOf(string w)
        {
            if (w.Length < 3) return -1;
            for (int i = 0; i < 7; i++) if (DayNames[i].StartsWith(w, StringComparison.Ordinal)) return i;
            return -1;
        }

        static int MonthOf(string w)
        {
            if (w.Length < 3) return 0;
            for (int i = 0; i < 12; i++) if (MonthNames[i].StartsWith(w, StringComparison.Ordinal)) return i + 1;
            return 0;
        }

        static int DayNumber(string w)
        {
            Match m = Ordinal.Match(w);
            int n = m.Success ? int.Parse(m.Groups[1].Value) : 0;
            return n >= 1 && n <= 31 ? n : 0;
        }

        // Plain words to an event: "lunch fri 1pm", "call mom tomorrow 6", "dentist 25 dec", "standup next mon 9:30am", "movie sat 3-5pm",
        // "ping sam in 20 min". baseDay: the day picked in the calendar (a time with no day goes there; with none picked, today or
        // tomorrow, whichever is still ahead). No day and no time: all day. A bare hour after a day or "at": 1-6 = pm, 7-11 = am
        // (the preview shows it, so a wrong guess is seen before it's saved). false: no title left
        public static bool QuickParse(string text, DateTime now, DateTime baseDay, out string title, out DateTime start, out DateTime end, out bool allDay)
        {
            title = ""; start = end = baseDay.Date; allDay = true;
            string[] w = (text ?? "").Trim().Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
            int n = w.Length;
            if (n == 0) return false;
            var lw = w.Select(x => x.Trim(',', '.', ';').ToLowerInvariant()).ToArray();
            var used = new bool[n];
            DateTime? date = null, rel = null;
            bool thisWeekday = false; // today's weekday named plainly ("fri" on a Friday): today if its time is still ahead
            // the day
            for (int i = 0; i < n; i++)
            {
                if (used[i]) continue;
                string t = lw[i];
                int dow = DayOf(t), month = MonthOf(t), num, k;
                if (t == "today") { date = now.Date; used[i] = true; }
                else if (t == "tomorrow" || t == "tmrw" || t == "tmr") { date = now.Date.AddDays(1); used[i] = true; }
                else if (dow >= 0)
                {
                    DateTime d = now.Date.AddDays(((dow - (int)now.DayOfWeek + 7) % 7) == 0 ? 7 : (dow - (int)now.DayOfWeek + 7) % 7);
                    used[i] = true;
                    thisWeekday = dow == (int)now.DayOfWeek && !(i > 0 && lw[i - 1] == "next");
                    if (i > 0 && lw[i - 1] == "next")
                    {
                        used[i - 1] = true;
                        if (d < now.Date.AddDays(7 - ((int)now.DayOfWeek + 6) % 7)) d = d.AddDays(7); // ("next": not one still in this Monday-to-Sunday week)
                    }
                    date = d;
                }
                else if (t == "in" && i + 2 < n && int.TryParse(lw[i + 1], out num) && num > 0 && num < 1000)
                {
                    string unit = lw[i + 2];
                    if (unit.StartsWith("day")) date = now.Date.AddDays(num);
                    else if (unit.StartsWith("week")) date = now.Date.AddDays(7 * num);
                    else if (unit.StartsWith("hour") || unit == "hr" || unit == "hrs") rel = now.AddHours(num);
                    else if (unit.StartsWith("min")) rel = now.AddMinutes(num);
                    else continue;
                    used[i] = used[i + 1] = used[i + 2] = true;
                }
                else if (month > 0 && ((i + 1 < n && !used[i + 1] && DayNumber(lw[i + 1]) > 0) || (i > 0 && !used[i - 1] && DayNumber(lw[i - 1]) > 0)))
                {
                    bool after = i + 1 < n && !used[i + 1] && DayNumber(lw[i + 1]) > 0; // "dec 25" or "25 dec"
                    int dayAt = after ? i + 1 : i - 1, year = now.Year;
                    k = DayNumber(lw[dayAt]);
                    if (k > DateTime.DaysInMonth(year, month)) continue;
                    DateTime d = new DateTime(year, month, k);
                    if (d < now.Date) { year++; if (k > DateTime.DaysInMonth(year, month)) continue; d = new DateTime(year, month, k); }
                    date = d;
                    used[i] = used[dayAt] = true;
                }
                else if (!rel.HasValue && DurWord.IsMatch(t)) // "20min", "2h", "90m"
                {
                    Match dm = DurWord.Match(t);
                    int amount = int.Parse(dm.Groups[1].Value);
                    if (amount == 0) continue;
                    rel = dm.Groups[2].Value.StartsWith("h") ? now.AddHours(amount) : now.AddMinutes(amount);
                    used[i] = true;
                }
                else
                {
                    DateTime iso;
                    if (Regex.IsMatch(t, @"^\d{4}-\d{2}-\d{2}$") && DateTime.TryParseExact(t, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out iso)) { date = iso; used[i] = true; }
                }
            }
            // the time
            bool timeSet = false, evening = lw.Any(x => x == "dinner" || x == "supper" || x == "evening" || x == "tonight" || x == "night");
            TimeSpan tod = TimeSpan.Zero, dur = TimeSpan.FromHours(1);
            for (int i = 0; i < n && !timeSet; i++)
            {
                if (used[i]) continue;
                string t = lw[i];
                DateTime s, e; bool ad;
                if (Range.IsMatch(t) || ClockTok.IsMatch(t))
                {
                    if (!ParseWhen(now.Date, t, out s, out e, out ad) || ad) continue;
                    tod = s.TimeOfDay; dur = e - s; timeSet = used[i] = true;
                }
                else if (t == "noon") { tod = TimeSpan.FromHours(12); timeSet = used[i] = true; }
                else if (Regex.IsMatch(t, @"^\d{1,2}$") && i > 0 && (lw[i - 1] == "at" || lw[i - 1] == "@" || (used[i - 1] && (date.HasValue || rel.HasValue))))
                {
                    int h = int.Parse(t);
                    if (h > 23) continue;
                    if ((h >= 1 && h <= 6) || (evening && h >= 7 && h <= 11)) h += 12; // (7-11 stay am, unless dinner / evening is said; 12 is noon, 13-23 are 24-hour)
                    tod = TimeSpan.FromHours(h); timeSet = used[i] = true;
                }
            }
            if (thisWeekday && timeSet && date.HasValue && date.Value == now.Date.AddDays(7) && now.Date + tod > now) date = now.Date; // (lunch fri 1pm, said on Friday morning)
            // "at" / "on" / "@" right before a day or a time belongs to it
            for (int i = 0; i + 1 < n; i++) if ((lw[i] == "at" || lw[i] == "on" || lw[i] == "@") && used[i + 1]) used[i] = true;
            title = string.Join(" ", w.Where((x, i) => !used[i]));
            if (title.Length == 0) return false;
            title = char.ToUpperInvariant(title[0]) + title.Substring(1);
            if (rel.HasValue) { start = rel.Value; end = start.AddHours(1); allDay = false; return true; }
            DateTime day = date.HasValue ? date.Value : !timeSet ? baseDay.Date
                : baseDay.Date != now.Date ? baseDay.Date : now.Date + tod > now ? now.Date : now.Date.AddDays(1); // (7am said at 10am: tomorrow's)
            if (!timeSet) { start = day; end = day.AddDays(1); allDay = true; return true; }
            allDay = false;
            start = day + tod;
            end = start + dur;
            return true;
        }

        // "", "all day" = all day; "3pm", "3:30 pm", "15:00", "3-4pm", "15:00-16:30", "11pm-1am" (1 hour unless an end is given)
        static readonly Regex Clock = new Regex(@"^(\d{1,2})(?::(\d{2}))?\s*(am|pm|a|p)?$", RegexOptions.IgnoreCase);
        public static bool ParseWhen(DateTime day, string text, out DateTime start, out DateTime end, out bool allDay)
        {
            text = (text ?? "").Trim().ToLowerInvariant();
            start = end = day.Date;
            allDay = text.Length == 0 || text == "all day";
            if (allDay) { end = day.Date.AddDays(1); return true; }
            string[] parts = text.Split(new[] { "-", "–", " to " }, StringSplitOptions.RemoveEmptyEntries).Select(p => p.Trim()).ToArray();
            if (parts.Length < 1 || parts.Length > 2) return false;
            string ampm = parts.Length == 2 ? Clock.Match(parts[1]).Groups[3].Value : ""; // "3-4pm": the start takes the end's pm
            TimeSpan a, b = TimeSpan.Zero;
            if (!At(parts[0], ampm, out a) || parts.Length == 2 && !At(parts[1], "", out b)) return false;
            if (ampm.StartsWith("p") && a > b) At(parts[0], "am", out a); // "11-1pm" is 11 am to 1 pm (a start with its own am/pm keeps it)
            start = day.Date + a;
            end = parts.Length == 2 ? day.Date + b : start.AddHours(1);
            if (end <= start) end = end.AddDays(1); // (past midnight)
            return true;
        }

        static bool At(string s, string ampmDefault, out TimeSpan t)
        {
            t = TimeSpan.Zero;
            Match m = Clock.Match(s);
            if (!m.Success) return false;
            int h = int.Parse(m.Groups[1].Value), min = m.Groups[2].Success ? int.Parse(m.Groups[2].Value) : 0;
            string ap = m.Groups[3].Success ? m.Groups[3].Value : ampmDefault;
            if (min > 59) return false;
            if (ap.Length > 0) { if (h < 1 || h > 12) return false; h = h % 12 + (ap.StartsWith("p") ? 12 : 0); }
            else if (h > 23) return false;
            t = new TimeSpan(h, min, 0);
            return true;
        }

        public static string Check()
        {
            DateTime d = new DateTime(2026, 12, 8), s, e; bool all;
            var bad = new List<string>();
            Func<string, DateTime, DateTime, bool, bool> ok = (txt, a, b, ad) => ParseWhen(d, txt, out s, out e, out all) && s == a && e == b && all == ad;
            if (!ok("", d, d.AddDays(1), true)) bad.Add("empty");
            if (!ok("3pm", d.AddHours(15), d.AddHours(16), false)) bad.Add("3pm");
            if (!ok("3:30 PM", d.AddHours(15.5), d.AddHours(16.5), false)) bad.Add("3:30 PM");
            if (!ok("15:00-16:30", d.AddHours(15), d.AddHours(16.5), false)) bad.Add("15:00-16:30");
            if (!ok("3-4pm", d.AddHours(15), d.AddHours(16), false)) bad.Add("3-4pm");
            if (!ok("11pm-1am", d.AddHours(23), d.AddHours(25), false)) bad.Add("11pm-1am");
            if (!ok("12am", d, d.AddHours(1), false)) bad.Add("12am");
            if (!ok("11-1pm", d.AddHours(11), d.AddHours(13), false)) bad.Add("11-1pm");
            if (ParseWhen(d, "25:00", out s, out e, out all) || ParseWhen(d, "lunch", out s, out e, out all)) bad.Add("accepted nonsense");

            // quick add, said on Saturday 12 Dec 2026 at 10:00
            DateTime now = new DateTime(2026, 12, 12, 10, 0, 0), today = now.Date;
            Func<string, DateTime, string, DateTime, DateTime, bool, bool> q = (txt, baseDay, t, a, b, ad) =>
            {
                string title; DateTime qs, qe; bool qa;
                return QuickParse(txt, now, baseDay, out title, out qs, out qe, out qa) && title == t && qs == a && qe == b && qa == ad;
            };
            Func<int, int, DateTime> dec = (day, hour) => new DateTime(2026, 12, day, hour, 0, 0);
            if (!q("lunch fri 1pm", today, "Lunch", dec(18, 13), dec(18, 14), false)) bad.Add("lunch fri 1pm");
            if (!q("call mom tomorrow 6", today, "Call mom", dec(13, 18), dec(13, 19), false)) bad.Add("call mom tomorrow 6");
            if (!q("dentist 25 dec", today, "Dentist", dec(25, 0), dec(26, 0), true)) bad.Add("dentist 25 dec");
            if (!q("standup next mon 9:30am", today, "Standup", new DateTime(2026, 12, 14, 9, 30, 0), new DateTime(2026, 12, 14, 10, 30, 0), false)) bad.Add("next mon");
            if (!q("meeting in 2 days 3pm", today, "Meeting", dec(14, 15), dec(14, 16), false)) bad.Add("in 2 days");
            if (!q("gym 7am", today, "Gym", dec(13, 7), dec(13, 8), false)) bad.Add("gym 7am (passed today: tomorrow)");
            if (!q("party dec 31 8pm", today, "Party", dec(31, 20), dec(31, 21), false)) bad.Add("dec 31");
            if (!q("movie sat 3-5pm", today, "Movie", dec(12, 15), dec(12, 17), false)) bad.Add("sat 3-5pm (today: still ahead)");
            if (!q("plan", today, "Plan", today, today.AddDays(1), true)) bad.Add("plan");
            if (!q("plan 2pm", dec(20, 0), "Plan", dec(20, 14), dec(20, 15), false)) bad.Add("picked day");
            if (!q("lunch with sam friday 12:30", today, "Lunch with sam", dec(18, 12).AddMinutes(30), dec(18, 13).AddMinutes(30), false)) bad.Add("12:30");
            if (!q("ping sam in 20 min", today, "Ping sam", dec(12, 10).AddMinutes(20), dec(12, 11).AddMinutes(20), false)) bad.Add("in 20 min");
            if (!q("trip 2027-01-05", today, "Trip", new DateTime(2027, 1, 5), new DateTime(2027, 1, 6), true)) bad.Add("iso date");
            if (!q("lunch sat 1pm", today, "Lunch", dec(12, 13), dec(12, 14), false)) bad.Add("today's weekday, time ahead");
            if (!q("gym sat 7am", today, "Gym", dec(19, 7), dec(19, 8), false)) bad.Add("today's weekday, time passed: next week");
            if (!q("lunch next sat 1pm", today, "Lunch", dec(19, 13), dec(19, 14), false)) bad.Add("next sat stays next week");
            if (!q("ping sam 20min", today, "Ping sam", dec(12, 10).AddMinutes(20), dec(12, 11).AddMinutes(20), false)) bad.Add("20min");
            if (!q("call 2h bob", today, "Call bob", dec(12, 12), dec(12, 13), false)) bad.Add("2h");
            if (!q("stretch 90m", today, "Stretch", dec(12, 11).AddMinutes(30), dec(12, 12).AddMinutes(30), false)) bad.Add("90m");
            if (!q("dinner fri 7", today, "Dinner", dec(18, 19), dec(18, 20), false)) bad.Add("dinner fri 7 is pm");
            if (!q("standup fri 9", today, "Standup", dec(18, 9), dec(18, 10), false)) bad.Add("fri 9 stays am");
            string tt; DateTime ds, de; bool da;
            if (QuickParse("tomorrow 3pm", now, today, out tt, out ds, out de, out da) || QuickParse("  ", now, today, out tt, out ds, out de, out da)) bad.Add("no title accepted");

            // the countdown, the week title, the clocks
            Func<int, string> cd = min => Countdown(now.AddMinutes(min), now.AddMinutes(min + 30), now);
            if (Calendar.InMin(40) != "in 40 min" || Calendar.InMin(0.2) != "in 1 min" || cd(40) != "in 40 min" || cd(125) != "in 2 h 5 min" || cd(120) != "in 2 h" || cd(0) != "now" || cd(-40) != "ended" || cd(60 * 30) != "") bad.Add("countdown");
            var inv = CultureInfo.InvariantCulture;
            if (Title(new DateTime(2026, 12, 9), false, inv) != "December 2026" || Title(new DateTime(2026, 12, 9), true, inv) != "6 – 12 Dec 2026"
                || Title(new DateTime(2026, 12, 30), true, inv) != "27 Dec – 2 Jan 2027") bad.Add("titles");
            string ct = ClockText("Tokyo", new DateTime(2026, 12, 13, 1, 5, 0), new DateTime(2026, 12, 12, 20, 0, 0));
            if (!ct.StartsWith("Tokyo ") || !ct.EndsWith(" +1") || !ClockText("LA", new DateTime(2026, 12, 11, 23, 0, 0), new DateTime(2026, 12, 12, 7, 0, 0)).EndsWith(" −1")) bad.Add("clock text");
            return bad.Count == 0 ? "PASS calendar menu: event times, quick add (lunch fri 1pm, call mom tomorrow 6, in 2 days, next mon, dec 31, ranges), countdowns, week title, world clocks"
                                  : "FAIL calendar menu: " + string.Join(", ", bad);
        }
    }
}
