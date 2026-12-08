// The drop-down under the menu bar's date (like Itsycal): this month with dots on days that have events (your Google
// calendars), today in red, and the next few days' events. Clicking an event with a Meet / Zoom / Teams link joins it.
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
        static Brush Freeze(Brush b) { b.Freeze(); return b; }

        // A clicked day (MinValue: none) in the open panel; its events and an Add box replace "Next few days"
        static DateTime picked;
        static Dropdown pickedIn;
        static string status; // the last add's result
        static string draftTitle = "", draftTime = ""; // what's typed, kept while the panel redraws (a wrong time, Google's answer)

        public static void Fill(Dropdown d)
        {
            if (d != pickedIn) { pickedIn = d; picked = DateTime.MinValue; status = null; draftTitle = draftTime = ""; } // (a fresh panel opens on the month)
            DateTime today = DateTime.Today, first = new DateTime(today.Year, today.Month, 1);
            var fmt = CultureInfo.CurrentCulture.DateTimeFormat;
            d.Add(Dropdown.Header(today.ToString("MMMM yyyy", CultureInfo.CurrentCulture), null));
            var grid = new UniformGrid { Columns = 7, Margin = new Thickness(10, 2, 10, 6) };
            for (int i = 0; i < 7; i++)
            {
                var t = Dropdown.Text(fmt.GetShortestDayName((DayOfWeek)(((int)fmt.FirstDayOfWeek + i) % 7)).Substring(0, 1), 11, Theme.Secondary, true);
                t.HorizontalAlignment = HorizontalAlignment.Center;
                grid.Children.Add(t);
            }
            int offset = ((int)first.DayOfWeek - (int)fmt.FirstDayOfWeek + 7) % 7;
            for (int i = 0; i < offset; i++) grid.Children.Add(new Border());
            var busy = Calendar.Between(first, first.AddMonths(1)).Select(e => e.Start.Date).ToLookup(x => x);
            for (int day = 1; day <= DateTime.DaysInMonth(today.Year, today.Month); day++)
            {
                DateTime date = first.AddDays(day - 1);
                bool now = date == today;
                var cell = new Grid { Height = 30, Background = Brushes.Transparent };
                if (now) cell.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Red, Margin = new Thickness(0, 0, 0, 4) });
                else if (date == picked) cell.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Theme.FillHover, Margin = new Thickness(0, 0, 0, 4) });
                cell.MouseLeftButtonUp += (s, e) => { picked = picked == date ? DateTime.MinValue : date; status = null; d.Rebuild(); }; // (again: back to the next few days)
                var n = Dropdown.Text(day.ToString(), 12.5, now ? Brushes.White : Theme.Primary, now);
                n.HorizontalAlignment = HorizontalAlignment.Center; n.VerticalAlignment = VerticalAlignment.Center; n.Margin = new Thickness(0, 0, 0, 4);
                cell.Children.Add(n);
                if (busy.Contains(date))
                    cell.Children.Add(new Ellipse { Width = 4, Height = 4, Fill = now ? Red : Theme.Secondary, VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 1) });
                grid.Children.Add(cell);
            }
            d.Add(grid);
            d.Add(Dropdown.Line());
            if (picked != DateTime.MinValue) { Day(d, picked); return; }
            if (Calendar.Urls.Count == 0) { d.Add(Dropdown.Info("Connect Google Calendar in Glass Settings to see your events here")); return; }
            d.Add(Dropdown.Section("Next few days"));
            var soon = Calendar.Between(DateTime.Now, today.AddDays(5)).Take(6).ToList();
            if (soon.Count == 0) { d.Add(Dropdown.Info("Nothing in the next 5 days")); return; }
            foreach (Calendar.Event e in soon)
            {
                string when = e.Start.Date == today ? e.Start.ToString("t", CultureInfo.CurrentCulture) : e.Start.ToString("ddd ", CultureInfo.CurrentCulture) + e.Start.ToString("t", CultureInfo.CurrentCulture); // ("ddd t" gave "Tue A": a lone t in a pattern is the AM/PM letter)
                string link = e.Link;
                d.Add(Dropdown.Row("", e.Title, e.Start <= DateTime.Now ? "Now" : when, false, () => { Dropdown.CloseAll(); if (link != null) Catalog.Open(link); }));
            }
        }

        // One day: its events (or none) and a box to add one, straight into Google Calendar
        static void Day(Dropdown d, DateTime day)
        {
            d.Add(Dropdown.Section(day.ToString("dddd d MMMM", CultureInfo.CurrentCulture)));
            var events = Calendar.Between(day, day.AddDays(1));
            if (events.Count == 0) d.Add(Dropdown.Info(Calendar.Urls.Count == 0 ? "No events (connect Google Calendar in Glass Settings to see yours)" : "No events"));
            foreach (Calendar.Event e in events)
            {
                bool allDay = e.Start == e.Start.Date && e.End >= e.Start.AddDays(1);
                string when = allDay ? "All day" : e.Start.ToString("t", CultureInfo.CurrentCulture);
                string link = e.Link;
                d.Add(Dropdown.Row("", e.Title, when, false, () => { Dropdown.CloseAll(); if (link != null) Catalog.Open(link); }));
            }
            d.Add(Dropdown.Line());
            if (!GoogleCalendar.Ready)
            {
                d.Add(Dropdown.Row("", "Add events…", "Set up", false, () => { Dropdown.CloseAll(); SettingsWindow.Open("Calendar"); }));
                return;
            }
            TextBox title = Box("New event"), time = Box("Time: 3pm, 15:00-16:30, empty = all day");
            title.Text = draftTitle; time.Text = draftTime;
            title.TextChanged += (s, e) => draftTitle = title.Text;
            time.TextChanged += (s, e) => draftTime = time.Text;
            Action add = () =>
            {
                DateTime start, end; bool allDay;
                string t = title.Text.Trim();
                if (t.Length == 0) { title.Focus(); return; }
                if (!ParseWhen(day, time.Text, out start, out end, out allDay)) { status = "Couldn't read that time (try 3pm or 15:00-16:30)"; d.Rebuild(); return; }
                status = "Adding…"; d.Rebuild();
                GoogleCalendar.AddEvent(t, start, allDay ? start : end, allDay, err => // (all day: Google's call takes the last day itself)
                {
                    // (not an all-day one: it showed as a 24-hour timed event; it arrives with the next calendar read)
                    if (err == null && !allDay) Calendar.Added(new Calendar.Event { Uid = "glass-" + Guid.NewGuid().ToString("N"), Title = t, Start = start, End = end });
                    status = err ?? "Added to Google Calendar";
                    if (err == null) draftTitle = draftTime = "";
                    if (d.IsLoaded && picked == day) d.Rebuild();
                });
            };
            KeyEventHandler enter = (s, e) => { if (e.Key == Key.Enter) { e.Handled = true; add(); } };
            title.KeyDown += enter; time.KeyDown += enter;
            d.Add(title);
            d.Add(time);
            d.Add(Dropdown.Row("", "Add to Google Calendar", null, false, add));
            if (status != null) d.Add(Dropdown.Info(status));
            title.Loaded += (s, e) => { if (status == null) title.Focus(); };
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

        // "", "all day" = all day; "3pm", "3:30 pm", "15:00", "3-4pm", "15:00-16:30", "11pm-1am" (1 hour unless an end is given)
        static readonly Regex Clock = new Regex(@"^(\d{1,2})(?::(\d{2}))?\s*(am|pm|a|p)?$", RegexOptions.IgnoreCase);
        public static bool ParseWhen(DateTime day, string text, out DateTime start, out DateTime end, out bool allDay)
        {
            text = (text ?? "").Trim().ToLowerInvariant();
            start = end = day.Date;
            allDay = text.Length == 0 || text == "all day";
            if (allDay) { end = day.Date.AddDays(1); return true; }
            string[] parts = text.Split(new[] { "-", "\u2013", " to " }, StringSplitOptions.RemoveEmptyEntries).Select(p => p.Trim()).ToArray();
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
            return bad.Count == 0 ? "PASS calendar event times (3pm, 3-4pm, 15:00-16:30, past midnight, all day)" : "FAIL calendar event times: " + string.Join(", ", bad);
        }
    }
}
