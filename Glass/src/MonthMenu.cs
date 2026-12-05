// The drop-down under the menu bar's date (like Itsycal): this month with dots on days that have events (your Google
// calendars), today in red, and the next few days' events. Clicking an event with a Meet / Zoom / Teams link joins it.
using System;
using System.Globalization;
using System.Linq;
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

        public static void Fill(Dropdown d)
        {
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
                var cell = new Grid { Height = 30 };
                if (now) cell.Children.Add(new Ellipse { Width = 24, Height = 24, Fill = Red, Margin = new Thickness(0, 0, 0, 4) });
                var n = Dropdown.Text(day.ToString(), 12.5, now ? Brushes.White : Theme.Primary, now);
                n.HorizontalAlignment = HorizontalAlignment.Center; n.VerticalAlignment = VerticalAlignment.Center; n.Margin = new Thickness(0, 0, 0, 4);
                cell.Children.Add(n);
                if (busy.Contains(date))
                    cell.Children.Add(new Ellipse { Width = 4, Height = 4, Fill = now ? Red : Theme.Secondary, VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 1) });
                grid.Children.Add(cell);
            }
            d.Add(grid);
            d.Add(Dropdown.Line());
            if (Calendar.Urls.Count == 0) { d.Add(Dropdown.Info("Connect Google Calendar in Glass Settings to see your events here")); return; }
            d.Add(Dropdown.Section("Next few days"));
            var soon = Calendar.Between(DateTime.Now, today.AddDays(5)).Take(6).ToList();
            if (soon.Count == 0) { d.Add(Dropdown.Info("Nothing in the next 5 days")); return; }
            foreach (Calendar.Event e in soon)
            {
                string when = e.Start.Date == today ? e.Start.ToString("t", CultureInfo.CurrentCulture) : e.Start.ToString("ddd t", CultureInfo.CurrentCulture);
                string link = e.Link;
                d.Add(Dropdown.Row("", e.Title, e.Start <= DateTime.Now ? "Now" : when, false, () => { Dropdown.CloseAll(); if (link != null) Catalog.Open(link); }));
            }
        }
    }
}
