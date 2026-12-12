// Calendar live activity: your next meeting shows in the Now Bar from 10 minutes before it starts, with a Join
// button when the invite has a Meet / Zoom / Teams link. Events come from Google Calendar's private iCal link, pasted
// once (Glass Settings > Connect Google Calendar). It's read every 5 minutes, read-only, and only events around now
// are kept. The link is a secret: it's kept in Windows Credential Manager (Creds) and never written to a file or the log.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Threading;

namespace Glass
{
    public static class Calendar
    {
        public class Event { public string Uid, Title, Location, Link; public DateTime Start, End; public int Cal = -1; } // local time; Cal: which of your calendars (-1: added from Glass)

        // Your calendars' private links (each Google calendar has its own; several are merged), space-separated
        public static List<string> Urls
        {
            get
            {
                string old = Settings.Get("calendar_ics", ""); // (an older Glass kept them in glass-settings: moved out on first read)
                if (old.Length > 0 && Creds.Set("calendar_ics", old)) Settings.Set("calendar_ics", "");
                return (old.Length > 0 ? old : Creds.Get("calendar_ics")).Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries).ToList();
            }
        }

        // Saves the list (empty: disconnects all) and reads it again. UI thread
        public static void SetUrls(IEnumerable<string> urls)
        {
            if (Creds.Set("calendar_ics", string.Join(" ", urls.Distinct()))) Settings.Set("calendar_ics", "");
            else Log.Write("calendar links: Windows didn't save them (Credential Manager holds about 2,500 characters)");
            Fetch();
        }
        static List<Event> soon = new List<Event>();
        static readonly Dictionary<string, List<Event>> byLink = new Dictionary<string, List<Event>>(); // the last good read of each
        static readonly HashSet<string> dismissed = new HashSet<string>();
        static bool fetching;
        static readonly Dictionary<string, int> lastStatus = new Dictionary<string, int>();
        public static event Action Changed; // after each read (UI thread): the calendar widget redraws its dots and list

        public static void Start()
        {
            var timer = new DispatcherTimer { Interval = TimeSpan.FromMinutes(5) };
            timer.Tick += (s, e) => Fetch();
            timer.Start();
            Fetch();
        }

        // Events added from Glass: Google's iCal link shows them only after a while, so they're kept here until it does
        // (a day at most)
        static readonly List<KeyValuePair<Event, DateTime>> added = new List<KeyValuePair<Event, DateTime>>(); // (and when)
        public static void Added(Event e)
        {
            added.Add(new KeyValuePair<Event, DateTime>(e, DateTime.Now));
            soon = soon.Concat(new[] { e }).OrderBy(x => x.Start).ToList();
            if (Changed != null) Changed();
        }

        static void Fetch()
        {
            List<string> urls = Urls;
            foreach (string gone in byLink.Keys.Where(k => !urls.Contains(k)).ToList()) byLink.Remove(gone);
            if (urls.Count == 0) { soon = added.Select(a => a.Key).ToList(); if (Changed != null) Changed(); return; } // (no iCal link: what Glass added still shows)
            if (fetching) return;
            fetching = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var got = new Dictionary<string, List<Event>>();
                for (int n = 0; n < urls.Count; n++)
                {
                    string url = urls[n], which = "calendar " + (n + 1);
                    try
                    {
                        {
                            string body = Http.Get(url, 20000);
                            if (body.IndexOf("BEGIN:VCALENDAR", StringComparison.Ordinal) < 0)
                            {
                                int seen; lock (lastStatus) lastStatus.TryGetValue(url, out seen);
                                if (seen != -1) { lock (lastStatus) lastStatus[url] = -1; Log.Write(which + ": the link isn't a calendar file (paste the \"Secret address in iCal format\")"); }
                                continue;
                            }
                            got[url] = Events(body, DateTime.Today.AddDays(-40), DateTime.Today.AddDays(70)); // (the widget shows this month and its neighbours)
                            foreach (Event ev in got[url]) ev.Cal = n; // (the colour bar in the calendar menu)
                        }
                        lock (lastStatus) lastStatus[url] = 200;
                    }
                    catch (WebException e)
                    {
                        // Offline: keeps what it had and tries again in 5 minutes. A refused link is logged once (not the link itself)
                        var r = e.Response as HttpWebResponse;
                        int code; lock (lastStatus) lastStatus.TryGetValue(url, out code);
                        if (r != null && (int)r.StatusCode != code) { lock (lastStatus) lastStatus[url] = (int)r.StatusCode; Log.Write(which + ": the link answered " + (int)r.StatusCode + " (paste it again in Glass Settings)"); }
                    }
                    catch (Exception e) { Log.Write(which + ": " + e.Message); }
                }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    fetching = false;
                    foreach (var kv in got) if (Urls.Contains(kv.Key)) byLink[kv.Key] = kv.Value;
                    // (the same meeting on two calendars shows once)
                    soon = byLink.Values.SelectMany(l => l).GroupBy(e => e.Uid + "@" + e.Start.Ticks).Select(g => g.First()).ToList();
                    added.RemoveAll(a => (DateTime.Now - a.Value).TotalHours > 24 || soon.Any(e => e.Title == a.Key.Title && e.Start == a.Key.Start));
                    soon = soon.Concat(added.Select(a => a.Key)).OrderBy(e => e.Start).ToList();
                    if (NowBar.Current != null) NowBar.Current.Update();
                    if (Changed != null) Changed();
                }));
            });
        }

        // The meeting to show now: from 10 minutes before its start until it ends (at most 15 minutes past the start)
        public static Event Next
        {
            get
            {
                DateTime now = DateTime.Now;
                foreach (Event e in soon)
                    if (now >= e.Start.AddMinutes(-10) && now < (e.End < e.Start.AddMinutes(15) ? e.End : e.Start.AddMinutes(15)) && !dismissed.Contains(Key(e))) return e;
                return null;
            }
        }

        // The next meeting in the coming 12 hours, or the one going on now (the clock widget's line)
        public static Event Upcoming
        {
            get
            {
                DateTime now = DateTime.Now;
                foreach (Event e in soon) if (e.End > now && e.Start < now.AddHours(12)) return e;
                return null;
            }
        }

        // Events overlapping [from, to), by start (only what was read: about 40 days back to 70 ahead)
        public static List<Event> Between(DateTime from, DateTime to) { return soon.Where(e => e.End > from && e.Start < to).ToList(); }

        // The one "in N min" (rounded up) every countdown line uses
        public static string InMin(double minutes) { return "in " + (int)Math.Ceiling(minutes) + " min"; }

        public static string Brief(Event e)
        {
            DateTime now = DateTime.Now;
            if (e.Start <= now) return "Now: " + e.Title + "  ·  until " + e.End.ToString("t", CultureInfo.CurrentCulture);
            double m = (e.Start - now).TotalMinutes;
            return e.Title + "  ·  " + e.Start.ToString("t", CultureInfo.CurrentCulture) + (m < 60 ? "  (" + InMin(m) + ")" : "");
        }

        static string Key(Event e) { return e.Uid + "@" + e.Start.Ticks; }
        public static void Dismiss(Event e) { dismissed.Add(Key(e)); }

        public static string When(Event e)
        {
            double m = (e.Start - DateTime.Now).TotalMinutes;
            return m > 0.5 ? InMin(m) : "now";
        }

        public static void Ask()
        {
            int have = Urls.Count;
            new TextPrompt(have == 0 ? "Google Calendar" : "Add a Google Calendar (" + have + " connected)",
                "Paste a calendar's \"Secret address in iCal format\" (Google Calendar > Settings > that calendar > Integrate calendar). " +
                "Each calendar (work, family...) has its own: add them one by one. Glass only reads them. Type off to disconnect all.",
                text =>
                {
                    string t = text.Trim();
                    if (t.Equals("off", StringComparison.OrdinalIgnoreCase)) { SetUrls(new string[0]); return; }
                    if (t.StartsWith("webcal://", StringComparison.OrdinalIgnoreCase)) t = "https://" + t.Substring(9);
                    if (!t.StartsWith("https://", StringComparison.OrdinalIgnoreCase) || t.Contains(" ")) return; // (not a link)
                    SetUrls(Urls.Concat(new[] { t }));
                }).Show();
        }

        // ---------------------------------------------------------- iCalendar (RFC 5545)

        class Prop { public string Name, Value; public Dictionary<string, string> Params = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase); }

        // The timed events (and repeats of recurring ones) that overlap [from, to] (local times), sorted by start.
        // All-day events are left out (they aren't meetings). Repeats: daily/weekly/monthly/yearly with INTERVAL,
        // COUNT, UNTIL, BYDAY (incl. "2TU"/"-1FR"), BYMONTHDAY, EXDATE, and single edited or cancelled occurrences.
        public static List<Event> Events(string ics, DateTime from, DateTime to)
        {
            DateTime fromUtc = from.ToUniversalTime(), toUtc = to.ToUniversalTime();
            var events = new List<List<Prop>>();
            List<Prop> cur = null;
            foreach (string line in Unfold(ics))
            {
                if (line.Equals("BEGIN:VEVENT", StringComparison.OrdinalIgnoreCase)) { cur = new List<Prop>(); continue; }
                if (line.Equals("END:VEVENT", StringComparison.OrdinalIgnoreCase)) { if (cur != null) events.Add(cur); cur = null; continue; }
                if (cur == null) continue;
                Prop p = Parse(line);
                if (p != null) cur.Add(p);
            }
            // Single occurrences that were edited or cancelled: their original slot in the series is skipped
            var moved = new HashSet<string>();
            foreach (var ev in events)
            {
                Prop rid = Get(ev, "RECURRENCE-ID");
                DateTime w; TimeZoneInfo z; bool allDay;
                if (rid != null && Wall(rid, out w, out z, out allDay)) moved.Add(Val(ev, "UID") + "@" + ToUtc(w, z).Ticks);
            }
            var list = new List<Event>();
            foreach (var ev in events)
            {
                if (Val(ev, "STATUS").Equals("CANCELLED", StringComparison.OrdinalIgnoreCase)) continue;
                Prop ds = Get(ev, "DTSTART");
                DateTime wall; TimeZoneInfo zone; bool allDay;
                if (ds == null || !Wall(ds, out wall, out zone, out allDay) || allDay) continue;
                DateTime startUtc = ToUtc(wall, zone);
                TimeSpan len = TimeSpan.Zero;
                Prop de = Get(ev, "DTEND");
                DateTime ew; TimeZoneInfo ez; bool ead;
                if (de != null && Wall(de, out ew, out ez, out ead)) len = ToUtc(ew, ez) - startUtc;
                else len = Duration(Val(ev, "DURATION"));
                if (len <= TimeSpan.Zero) len = TimeSpan.FromMinutes(15);
                string uid = Val(ev, "UID");
                var e0 = new Event
                {
                    Uid = uid,
                    Title = Text(Val(ev, "SUMMARY")).Trim(),
                    Location = Text(Val(ev, "LOCATION")).Trim(),
                    Link = Link(ev)
                };
                if (e0.Title.Length == 0) e0.Title = "(No title)";
                string rule = Val(ev, "RRULE");
                if (rule.Length == 0 || Get(ev, "RECURRENCE-ID") != null) { Add(list, e0, startUtc, len, fromUtc, toUtc); continue; }
                var skip = new HashSet<long>();
                foreach (Prop x in ev.Where(q => q.Name == "EXDATE"))
                    foreach (string v in x.Value.Split(','))
                    {
                        var one = new Prop { Name = x.Name, Value = v, Params = x.Params };
                        DateTime xw; TimeZoneInfo xz; bool xad;
                        if (Wall(one, out xw, out xz, out xad)) skip.Add(ToUtc(xw, xz).Ticks);
                    }
                DateTime endWall = TimeZoneInfo.ConvertTimeFromUtc(toUtc, zone).AddDays(1);
                foreach (DateTime occ in Repeat(wall, rule, endWall, zone, TimeZoneInfo.ConvertTimeFromUtc(fromUtc, zone) - len - TimeSpan.FromDays(1)))
                {
                    DateTime u = ToUtc(occ, zone);
                    if (skip.Contains(u.Ticks) || moved.Contains(uid + "@" + u.Ticks)) continue;
                    Add(list, e0, u, len, fromUtc, toUtc);
                }
            }
            return list.OrderBy(e => e.Start).ToList();
        }

        static void Add(List<Event> list, Event e0, DateTime startUtc, TimeSpan len, DateTime fromUtc, DateTime toUtc)
        {
            if (startUtc + len <= fromUtc || startUtc >= toUtc) return;
            list.Add(new Event { Uid = e0.Uid, Title = e0.Title, Location = e0.Location, Link = e0.Link, Start = startUtc.ToLocalTime(), End = (startUtc + len).ToLocalTime() });
        }

        // Start times (wall clock, in the event's own time zone) of a repeating event, from its first (or, without a COUNT
        // to keep, from 'from') up to 'end'
        public static IEnumerable<DateTime> Repeat(DateTime start, string rule, DateTime end, TimeZoneInfo zone, DateTime? from = null)
        {
            var r = new Dictionary<string, string>();
            foreach (string part in rule.Split(';')) { int i = part.IndexOf('='); if (i > 0) r[part.Substring(0, i).ToUpperInvariant()] = part.Substring(i + 1).ToUpperInvariant(); }
            string freq, s;
            if (!r.TryGetValue("FREQ", out freq)) yield break;
            // Parts this walk doesn't read (BYSETPOS "last weekday", BYWEEKNO, a yearly "2nd Sunday of March"): the first one
            // only, never a wrong date every day (Outlook's yearly BYMONTH/BYMONTHDAY naming the start day is fine)
            string inv = start.Month.ToString(CultureInfo.InvariantCulture), day = start.Day.ToString(CultureInfo.InvariantCulture);
            bool plain = r.Keys.All(k => k == "FREQ" || k == "INTERVAL" || k == "COUNT" || k == "UNTIL" || k == "WKST" || k == "BYDAY" || k == "BYMONTHDAY" || k == "BYMONTH")
                && (!r.ContainsKey("BYMONTH") || (freq == "YEARLY" && r["BYMONTH"] == inv))
                && (freq != "YEARLY" || (!r.ContainsKey("BYDAY") && (!r.ContainsKey("BYMONTHDAY") || r["BYMONTHDAY"] == day)));
            if (!plain) { if (start <= end) yield return start; yield break; }
            int interval = 1, count = int.MaxValue, n;
            if (r.TryGetValue("INTERVAL", out s) && int.TryParse(s, out n) && n > 0) interval = n;
            if (r.TryGetValue("COUNT", out s) && int.TryParse(s, out n)) count = n;
            DateTime? untilUtc = null;
            if (r.TryGetValue("UNTIL", out s))
            {
                DateTime u;
                if (s.Length == 8 && DateTime.TryParseExact(s, "yyyyMMdd", CultureInfo.InvariantCulture, DateTimeStyles.None, out u)) untilUtc = ToUtc(u.AddDays(1).AddTicks(-1), zone);
                else if (DateTime.TryParseExact(s.TrimEnd('Z'), "yyyyMMdd'T'HHmmss", CultureInfo.InvariantCulture, DateTimeStyles.None, out u))
                    untilUtc = s.EndsWith("Z") ? DateTime.SpecifyKind(u, DateTimeKind.Utc) : ToUtc(u, zone);
            }
            var days = new List<Tuple<int, DayOfWeek>>(); // (which one in the month, 0 = every; day)
            if (r.TryGetValue("BYDAY", out s))
                foreach (string d in s.Split(','))
                {
                    Match m = Regex.Match(d.Trim(), @"^([+-]?\d{1,2})?(MO|TU|WE|TH|FR|SA|SU)$");
                    if (!m.Success) continue;
                    int ord = m.Groups[1].Success ? int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture) : 0;
                    days.Add(Tuple.Create(ord, (DayOfWeek)Array.IndexOf(new[] { "SU", "MO", "TU", "WE", "TH", "FR", "SA" }, m.Groups[2].Value)));
                }
            var monthDays = new List<int>();
            if (r.TryGetValue("BYMONTHDAY", out s)) foreach (string d in s.Split(',')) if (int.TryParse(d, out n) && n != 0) monthDays.Add(n);
            int wkst = 1; // the week's first day (MO unless the rule says)
            if (r.TryGetValue("WKST", out s)) { int k = Array.IndexOf(new[] { "SU", "MO", "TU", "WE", "TH", "FR", "SA" }, s); if (k >= 0) wkst = k; }
            DateTime week0 = start.Date.AddDays(-(((int)start.DayOfWeek - wkst + 7) % 7));
            int done = 0;
            DateTime first = start.Date; // (a daily since 2019: walked from the shown days, not every day since)
            if (count == int.MaxValue && from != null && from.Value.Date > first) first = from.Value.Date;
            for (DateTime d = first; d <= end.Date; d = d.AddDays(1))
            {
                int dim = DateTime.DaysInMonth(d.Year, d.Month);
                bool hit;
                switch (freq)
                {
                    case "DAILY": hit = (d - start.Date).Days % interval == 0 && (days.Count == 0 || days.Any(x => x.Item2 == d.DayOfWeek)); break;
                    case "WEEKLY": hit = (d - week0).Days / 7 % interval == 0 && (days.Count == 0 ? d.DayOfWeek == start.DayOfWeek : days.Any(x => x.Item2 == d.DayOfWeek)); break;
                    case "MONTHLY":
                        hit = ((d.Year - start.Year) * 12 + d.Month - start.Month) % interval == 0 &&
                            (monthDays.Count > 0 ? monthDays.Any(x => x > 0 ? x == d.Day : dim + x + 1 == d.Day)
                            : days.Count > 0 ? days.Any(x => x.Item2 == d.DayOfWeek && (x.Item1 == 0 || (x.Item1 > 0 ? (d.Day - 1) / 7 + 1 == x.Item1 : (dim - d.Day) / 7 + 1 == -x.Item1)))
                            : d.Day == start.Day);
                        break;
                    case "YEARLY": hit = (d.Year - start.Year) % interval == 0 && d.Month == start.Month && d.Day == start.Day; break;
                    default: yield break;
                }
                if (!hit) continue;
                DateTime occ = d + start.TimeOfDay;
                if (occ < start) continue;
                if (untilUtc != null && ToUtc(occ, zone) > untilUtc.Value) yield break;
                if (++done > count) yield break;
                yield return occ;
            }
        }

        static IEnumerable<string> Unfold(string ics)
        {
            var sb = new StringBuilder();
            foreach (string raw in ics.Replace("\r\n", "\n").Split('\n'))
            {
                if (raw.Length > 0 && (raw[0] == ' ' || raw[0] == '\t')) { sb.Append(raw, 1, raw.Length - 1); continue; } // a folded line goes on
                if (sb.Length > 0) yield return sb.ToString();
                sb.Clear().Append(raw);
            }
            if (sb.Length > 0) yield return sb.ToString();
        }

        // NAME;PARAM=x;PARAM="a:b":value
        static Prop Parse(string line)
        {
            bool quoted = false;
            int colon = -1;
            for (int i = 0; i < line.Length && colon < 0; i++) { if (line[i] == '"') quoted = !quoted; else if (line[i] == ':' && !quoted) colon = i; }
            if (colon <= 0) return null;
            string[] head = line.Substring(0, colon).Split(';');
            var p = new Prop { Name = head[0].ToUpperInvariant(), Value = line.Substring(colon + 1) };
            for (int i = 1; i < head.Length; i++) { int eq = head[i].IndexOf('='); if (eq > 0) p.Params[head[i].Substring(0, eq)] = head[i].Substring(eq + 1).Trim('"'); }
            return p;
        }

        static Prop Get(List<Prop> ev, string name) { return ev.FirstOrDefault(p => p.Name == name); }
        static string Val(List<Prop> ev, string name) { Prop p = Get(ev, name); return p != null ? p.Value : ""; }
        static string Text(string v) { return Regex.Replace(v ?? "", @"\\([\\;,nN])", m => m.Groups[1].Value == "n" || m.Groups[1].Value == "N" ? "\n" : m.Groups[1].Value); }

        // A date-time property as wall-clock time plus the zone it's in (UTC for a "Z" value)
        static bool Wall(Prop p, out DateTime wall, out TimeZoneInfo zone, out bool allDay)
        {
            string v = p.Value.Trim();
            zone = TimeZoneInfo.Local;
            allDay = v.Length == 8;
            if (allDay) return DateTime.TryParseExact(v, "yyyyMMdd", CultureInfo.InvariantCulture, DateTimeStyles.None, out wall);
            if (!DateTime.TryParseExact(v.TrimEnd('Z'), "yyyyMMdd'T'HHmmss", CultureInfo.InvariantCulture, DateTimeStyles.None, out wall)) return false;
            string tz;
            if (v.EndsWith("Z")) zone = TimeZoneInfo.Utc;
            else if (p.Params.TryGetValue("TZID", out tz)) zone = Zone(tz);
            return true;
        }

        static DateTime ToUtc(DateTime wall, TimeZoneInfo zone)
        {
            wall = DateTime.SpecifyKind(wall, DateTimeKind.Unspecified);
            if (zone.IsInvalidTime(wall)) wall = wall.AddHours(1); // (inside a daylight-saving jump)
            return TimeZoneInfo.ConvertTimeToUtc(wall, zone);
        }

        static TimeSpan Duration(string v)
        {
            Match m = Regex.Match(v ?? "", @"^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$");
            if (!m.Success) return TimeSpan.Zero;
            Func<int, int> g = i => m.Groups[i].Success ? int.Parse(m.Groups[i].Value) : 0;
            return new TimeSpan(g(1) * 7 + g(2), g(3), g(4), g(5));
        }

        static readonly Regex Meeting = new Regex(@"https://(meet\.google\.com/[a-z]{3,4}-[a-z]{4}-[a-z]{3,4}|([\w-]+\.)?zoom\.us/(j|my|w)/[^\s<>""\\]+|teams\.microsoft\.com/l/meetup-join/[^\s<>""\\]+|teams\.live\.com/meet/[^\s<>""\\]+)", RegexOptions.IgnoreCase);

        static string Link(List<Prop> ev)
        {
            foreach (string name in new[] { "X-GOOGLE-CONFERENCE", "LOCATION", "DESCRIPTION", "URL" })
            {
                Match m = Meeting.Match(Text(Val(ev, name)));
                if (m.Success) return m.Value;
            }
            return null;
        }

        // Google writes time zones as "Asia/Dubai"; Windows wants "Arabian Standard Time" (Windows' ICU translates)
        static readonly Dictionary<string, TimeZoneInfo> zones = new Dictionary<string, TimeZoneInfo>();
        [DllImport("icu.dll", CharSet = CharSet.Unicode)] static extern int ucal_getWindowsTimeZoneID(string id, int len, StringBuilder winid, int cap, ref int status);

        static TimeZoneInfo Zone(string id)
        {
            TimeZoneInfo z;
            lock (zones) if (zones.TryGetValue(id, out z)) return z;
            z = TimeZoneInfo.Local;
            try { z = TimeZoneInfo.FindSystemTimeZoneById(id); } // (Outlook writes Windows names)
            catch
            {
                try
                {
                    var sb = new StringBuilder(128);
                    int err = 0;
                    if (ucal_getWindowsTimeZoneID(id, id.Length, sb, sb.Capacity, ref err) > 0 && err <= 0) z = TimeZoneInfo.FindSystemTimeZoneById(sb.ToString());
                }
                catch (Exception e) { Log.Write("calendar time zone " + id + ": " + e.Message); }
            }
            lock (zones) zones[id] = z;
            return z;
        }

        // --shot self-check: a weekly meeting (Tue/Thu, one skipped, one moved), a one-off in UTC, an all-day event
        public static string Check()
        {
            string ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Asia/Dubai:20261201T100000\r\nDTEND;TZID=Asia/Dubai:20261201T103000\r\n" +
                "RRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20261231T000000Z\r\nEXDATE;TZID=Asia/Dubai:20261203T100000\r\nSUMMARY:Stand \r\n up\r\nDESCRIPTION:Join: https://meet.google.com/abc-defg-hij\\nThanks\r\nEND:VEVENT\r\n" +
                "BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=Asia/Dubai:20261208T100000\r\nDTSTART;TZID=Asia/Dubai:20261208T110000\r\nDTEND;TZID=Asia/Dubai:20261208T113000\r\nSUMMARY:Stand up (moved)\r\nEND:VEVENT\r\n" +
                "BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20261209T060000Z\r\nDTEND:20261209T070000Z\r\nSUMMARY:One-off\r\nLOCATION:https://us02web.zoom.us/j/123?pwd=x\r\nEND:VEVENT\r\n" +
                "BEGIN:VEVENT\r\nUID:c\r\nDTSTART;VALUE=DATE:20261209\r\nSUMMARY:All day\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
            List<Event> l = Events(ics, new DateTime(2026, 11, 30, 0, 0, 0, DateTimeKind.Utc).ToLocalTime(), new DateTime(2026, 12, 11, 0, 0, 0, DateTimeKind.Utc).ToLocalTime());
            Func<int, int, int, string> at = (d, h, mi) => new DateTime(2026, 12, d, h, mi, 0, DateTimeKind.Utc).ToLocalTime().ToString("dd HH:mm");
            string got = string.Join(", ", l.Select(e => e.Start.ToString("dd HH:mm") + " " + e.Title));
            string want = at(1, 6, 0) + " Stand up, " + at(8, 7, 0) + " Stand up (moved), " + at(9, 6, 0) + " One-off, " + at(10, 6, 0) + " Stand up";
            bool ok = got == want && l[0].Link == "https://meet.google.com/abc-defg-hij" && l[2].Link == "https://us02web.zoom.us/j/123?pwd=x" && l[0].End - l[0].Start == TimeSpan.FromMinutes(30);
            // a rule part it can't read: only the first; a daily since 2020 starts at the window; Outlook's yearly still repeats
            TimeZoneInfo z = TimeZoneInfo.Utc;
            ok &= Repeat(new DateTime(2026, 12, 1, 9, 0, 0), "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", new DateTime(2027, 3, 1), z).Count() == 1;
            List<DateTime> daily = Repeat(new DateTime(2020, 1, 1, 9, 0, 0), "FREQ=DAILY;INTERVAL=2", new DateTime(2026, 12, 10), z, new DateTime(2026, 12, 1)).ToList();
            ok &= daily.Count == 5 && daily[0] == new DateTime(2026, 12, 1, 9, 0, 0); // (2020-01-01 + every 2nd day: Dec 1, 3, 5, 7, 9)
            ok &= Repeat(new DateTime(2020, 12, 7, 9, 0, 0), "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=7", new DateTime(2026, 12, 31), z, new DateTime(2026, 12, 1)).SequenceEqual(new[] { new DateTime(2026, 12, 7, 9, 0, 0) });
            return (ok ? "PASS" : "FAIL [" + got + "]") + " calendar check";
        }
    }
}
