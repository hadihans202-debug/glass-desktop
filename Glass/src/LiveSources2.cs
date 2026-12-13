// Live activities for the menu-bar pill (NowBar.cs): a stopwatch, live scores of the teams you follow, and the game
// you're playing (with G-Helper's mode). Each keeps cheap state the pill reads; Changed comes on the UI thread.
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Threading;

namespace Glass
{
    // ---------------------------------------------------------------- stopwatch ("stopwatch" in Spotlight)

    public static class LapWatch
    {
        public static event Action Changed;
        public static bool Running, Paused;
        static readonly System.Diagnostics.Stopwatch clock = new System.Diagnostics.Stopwatch(); // (not wall time: a clock change can't skew it)
        static readonly List<TimeSpan> laps = new List<TimeSpan>();
        public static readonly ReadOnlyCollection<TimeSpan> Laps = laps.AsReadOnly(); // each lap's own length, oldest first

        public static TimeSpan Elapsed { get { return clock.Elapsed; } }

        public static void Start()
        {
            if (Running && !Paused) return;
            if (!Running) { laps.Clear(); clock.Reset(); }
            Running = true;
            Paused = false;
            clock.Start();
            Tell();
        }

        public static void Pause(bool pause)
        {
            if (!Running || pause == Paused) return;
            if (pause) clock.Stop(); else clock.Start();
            Paused = pause;
            Tell();
        }

        public static void Lap()
        {
            if (!Running) return;
            TimeSpan before = TimeSpan.Zero;
            foreach (TimeSpan l in laps) before += l;
            laps.Add(clock.Elapsed - before);
            Tell();
        }

        public static void Reset() { Running = Paused = false; clock.Reset(); laps.Clear(); Tell(); }

        public static string Check()
        {
            Reset();
            Start(); Thread.Sleep(30); Lap(); Thread.Sleep(30); Lap(); Pause(true);
            TimeSpan held = Elapsed; Thread.Sleep(30);
            bool ok = Laps.Count == 2 && Laps[0] > TimeSpan.Zero && Laps[1] > TimeSpan.Zero && Elapsed == held && Laps[0] + Laps[1] <= held;
            Pause(false); Thread.Sleep(20); ok &= Elapsed > held;
            Reset(); ok &= !Running && Elapsed == TimeSpan.Zero && Laps.Count == 0;
            return (ok ? "PASS" : "FAIL") + " stopwatch check";
        }

        static void Tell() { if (Changed != null) Changed(); }
    }

    // ---------------------------------------------------------------- live scores ("follow arsenal" in Spotlight)

    public static class Scores
    {
        public static event Action Changed;
        public static bool Active, Live, Finished;
        public static string Home, Away, Clock, League, LastEvent;
        public static int HomeScore, AwayScore;

        // ESPN's public scoreboards (no key). Whole boards are fetched and your teams found here: no team name goes online.
        // (No cricket: ESPN's site API has no general board for it, only per-series ids, and its scores read "245/6".)
        static readonly string[][] Boards =
        {
            new[] { "soccer/eng.1", "Premier League" }, new[] { "soccer/esp.1", "LaLiga" }, new[] { "soccer/ita.1", "Serie A" },
            new[] { "soccer/ger.1", "Bundesliga" }, new[] { "soccer/fra.1", "Ligue 1" }, new[] { "soccer/uefa.champions", "Champions League" },
            new[] { "soccer/uefa.europa", "Europa League" }, new[] { "soccer/usa.1", "MLS" }, new[] { "soccer/eng.fa", "FA Cup" },
            new[] { "soccer/fifa.world", "World Cup" }, new[] { "basketball/nba", "NBA" }, new[] { "football/nfl", "NFL" },
            new[] { "baseball/mlb", "MLB" }, new[] { "hockey/nhl", "NHL" },
        };

        public class Match
        {
            public string Board, Sport, Id, State, Home, Away, Clock;
            public string[] HomeNames, AwayNames;
            public int HomeScore, AwayScore;
            public DateTime Start, Ended = DateTime.MinValue; // UTC; Ended: when Glass saw it finish
        }

        static Dispatcher ui;
        static DispatcherTimer tick, clear;
        static List<Match> mine = new List<Match>(); // your teams' matches on the boards last read
        static DateTime scanned = DateTime.MinValue;
        static bool fetching;
        static string shownId;

        public static List<string> Followed
        {
            get { return Settings.Get("follow_teams", "").Split(',').Select(s => s.Trim()).Where(s => s.Length > 0).ToList(); }
        }

        public static void Start()
        {
            if (ui != null) return;
            ui = App.Wpf.Dispatcher;
            tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(60) };
            tick.Tick += (s, e) => Tick();
            tick.Start();
            clear = new DispatcherTimer { Interval = TimeSpan.FromSeconds(15) };
            clear.Tick += (s, e) => { clear.Stop(); LastEvent = null; Tell(); };
            Tick();
        }

        public static void Follow(string team)
        {
            team = team.Replace(",", " ").Trim();
            List<string> list = Followed;
            if (team.Length == 0 || list.Any(t => t.Equals(team, StringComparison.OrdinalIgnoreCase))) return;
            list.Add(team);
            Settings.Set("follow_teams", string.Join(",", list));
            scanned = DateTime.MinValue; // (look for its match now, not at the next hourly scan)
            if (ui != null) Tick();
        }

        public static void Unfollow(string team)
        {
            List<string> list = Followed;
            list.RemoveAll(t => t.Equals(team.Trim(), StringComparison.OrdinalIgnoreCase));
            Settings.Set("follow_teams", string.Join(",", list));
            mine = mine.Where(m => Follows(m, list)).ToList();
            Show();
        }

        // Every minute, no I/O here: an hourly scan of all boards, and the boards with a match on (10 min before kick-off to the end)
        static void Tick()
        {
            List<string> teams = Followed;
            if (teams.Count == 0) { mine.Clear(); Show(); return; }
            DateTime now = DateTime.UtcNow;
            bool scan = now - scanned >= TimeSpan.FromHours(1);
            List<string> boards = scan ? Boards.Select(b => b[0]).ToList() : mine.Where(m => Watching(m, now)).Select(m => m.Board).Distinct().ToList();
            if (boards.Count > 0 && !fetching && Glass.Focus.GameHold() == null && System.Net.NetworkInformation.NetworkInterface.GetIsNetworkAvailable())
            {
                fetching = true;
                if (scan) scanned = now; // (ESPN down or slow: tried again next hour, not every minute)
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    var got = new Dictionary<string, List<Match>>();
                    foreach (string b in boards)
                    {
                        string body = Get("https://site.api.espn.com/apis/site/v2/sports/" + b + "/scoreboard");
                        if (body == null) continue;
                        try { got[b] = Parse(body, b).Where(m => Follows(m, teams)).ToList(); }
                        catch (Exception e) { Log.Write("scores: " + b + " " + e.Message); }
                    }
                    ui.BeginInvoke(new Action(() => { fetching = false; Merge(got); }));
                });
            }
            Show();
        }

        static bool Watching(Match m, DateTime now)
        {
            return m.State != "post" && now >= m.Start.AddMinutes(-10) && now - m.Start < TimeSpan.FromHours(8);
        }

        static void Merge(Dictionary<string, List<Match>> got)
        {
            DateTime now = DateTime.UtcNow;
            var next = mine.Where(m => !got.ContainsKey(m.Board)).ToList();
            foreach (var board in got)
                foreach (Match m in board.Value)
                {
                    Match old = mine.FirstOrDefault(o => o.Id == m.Id && o.Board == m.Board);
                    if (old != null)
                    {
                        m.Ended = m.State == "post" && old.State != "post" ? now : old.Ended;
                        if (m.Id == shownId && m.State != "pre")
                        {
                            string by = m.HomeScore > old.HomeScore ? m.Home : m.AwayScore > old.AwayScore ? m.Away : null;
                            if (by != null) { LastEvent = (m.Sport == "soccer" || m.Sport == "hockey" ? "GOAL " : "SCORE ") + by; clear.Stop(); clear.Start(); }
                        }
                    }
                    next.Add(m);
                }
            mine = next;
            Show();
        }

        // Live first, then the next kick-off within 10 minutes, then one that ended less than 10 minutes ago
        static Match Pick(DateTime now)
        {
            return mine.Where(m => m.State == "in").OrderBy(m => m.Start).FirstOrDefault()
                ?? mine.Where(m => m.State == "pre" && m.Start - now <= TimeSpan.FromMinutes(10) && now - m.Start < TimeSpan.FromHours(8)).OrderBy(m => m.Start).FirstOrDefault()
                ?? mine.Where(m => m.State == "post" && now - m.Ended < TimeSpan.FromMinutes(10)).OrderByDescending(m => m.Ended).FirstOrDefault();
        }

        static void Show()
        {
            Match m = Pick(DateTime.UtcNow);
            string league = m == null ? null : Boards.First(b => b[0] == m.Board)[1];
            bool same = (m != null) == Active && (m == null || (m.Id == shownId && m.Home == Home && m.Away == Away && m.HomeScore == HomeScore &&
                m.AwayScore == AwayScore && m.Clock == Clock && (m.State == "in") == Live && (m.State == "post") == Finished && league == League));
            if (same) return;
            Active = m != null;
            shownId = m == null ? null : m.Id;
            Home = m == null ? null : m.Home; Away = m == null ? null : m.Away;
            HomeScore = m == null ? 0 : m.HomeScore; AwayScore = m == null ? 0 : m.AwayScore;
            Clock = m == null ? null : m.Clock; League = league;
            Live = m != null && m.State == "in"; Finished = m != null && m.State == "post";
            if (m == null) LastEvent = null;
            Tell();
        }

        static bool Follows(Match m, List<string> teams)
        {
            return teams.Any(t => m.HomeNames.Concat(m.AwayNames).Any(n => string.Equals(n, t, StringComparison.OrdinalIgnoreCase)));
        }

        // The body, or null when offline / slow / refused
        static string Get(string url)
        {
            try { return Http.Get(url, 10000, "Glass desktop", true); } // (the scores feed: compressed, as before)
            catch { return null; }
        }

        static Dictionary<string, object> D(Dictionary<string, object> d, string key)
        {
            object o; return d != null && d.TryGetValue(key, out o) ? o as Dictionary<string, object> : null;
        }

        static string S(Dictionary<string, object> d, string key)
        {
            object o; return d != null && d.TryGetValue(key, out o) && o != null ? Convert.ToString(o, CultureInfo.InvariantCulture) : "";
        }

        public static List<Match> Parse(string json, string board)
        {
            var list = new List<Match>();
            var root = new JavaScriptSerializer { MaxJsonLength = int.MaxValue }.DeserializeObject(json) as Dictionary<string, object>;
            object evs;
            if (root == null || !root.TryGetValue("events", out evs) || !(evs is object[])) return list;
            string sport = board.Substring(0, board.IndexOf('/'));
            foreach (object o in (object[])evs)
            {
                var ev = o as Dictionary<string, object>;
                object comps;
                if (ev == null || !ev.TryGetValue("competitions", out comps) || !(comps is object[]) || ((object[])comps).Length == 0) continue;
                var comp = ((object[])comps)[0] as Dictionary<string, object>;
                var status = D(ev, "status") ?? D(comp, "status");
                var type = D(status, "type");
                string typeName = S(type, "name"), state = S(type, "state");
                if (typeName.Contains("POSTPONED") || typeName.Contains("CANCELED") || state.Length == 0) continue;
                DateTime start;
                if (!DateTime.TryParse(S(ev, "date"), CultureInfo.InvariantCulture, DateTimeStyles.AdjustToUniversal | DateTimeStyles.AssumeUniversal, out start)) continue;
                object teams;
                if (comp == null || !comp.TryGetValue("competitors", out teams) || !(teams is object[])) continue;
                var m = new Match { Board = board, Sport = sport, Id = S(ev, "id"), State = state, Start = start };
                foreach (object c in (object[])teams)
                {
                    var cd = c as Dictionary<string, object>;
                    var team = D(cd, "team");
                    if (team == null) continue;
                    string[] names = { S(team, "displayName"), S(team, "shortDisplayName"), S(team, "abbreviation"), S(team, "name"), S(team, "location") };
                    string shortName = names[1].Length > 0 ? names[1] : names[0];
                    int score; int.TryParse(S(cd, "score"), NumberStyles.Integer, CultureInfo.InvariantCulture, out score);
                    if (S(cd, "homeAway") == "home") { m.Home = shortName; m.HomeNames = names; m.HomeScore = score; }
                    else { m.Away = shortName; m.AwayNames = names; m.AwayScore = score; }
                }
                if (m.HomeNames == null || m.AwayNames == null) continue;
                int period; int.TryParse(S(status, "period"), out period);
                m.Clock = ClockText(sport, state, typeName, period, S(status, "displayClock"), S(type, "shortDetail"), start);
                list.Add(m);
            }
            return list;
        }

        // "67'", "HT", "FT", "Q3 4:12", "P2 12:00", "Top 5th", or the kick-off in local time ("20:45")
        static string ClockText(string sport, string state, string typeName, int period, string clock, string detail, DateTime start)
        {
            if (state == "pre") return start.ToLocalTime().ToString("HH:mm");
            if (typeName == "STATUS_HALFTIME") return "HT";
            if (state == "post") return sport == "soccer" ? (detail.Length > 0 && detail.Length <= 6 ? detail : "FT") : "Final";
            if (sport == "basketball" || sport == "football") return (period > 4 ? "OT" : "Q" + period) + " " + clock;
            if (sport == "hockey") return (period > 3 ? "OT" : "P" + period) + " " + clock;
            return detail;
        }

        static void Tell() { if (Changed != null) Changed(); }

        // Parsing of a trimmed ESPN board (no network)
        public static string Check()
        {
            const string sample = @"{""leagues"":[{""abbreviation"":""EPL""}],""events"":[
 {""id"":""1"",""date"":""2026-12-06T15:00Z"",""competitions"":[{""competitors"":[
   {""homeAway"":""home"",""score"":""2"",""team"":{""displayName"":""Arsenal"",""shortDisplayName"":""Arsenal"",""abbreviation"":""ARS"",""name"":""Arsenal"",""location"":""Arsenal""}},
   {""homeAway"":""away"",""score"":""1"",""team"":{""displayName"":""Manchester City"",""shortDisplayName"":""Man City"",""abbreviation"":""MNC"",""name"":""Manchester City"",""location"":""Manchester City""}}]}],
  ""status"":{""clock"":4020.0,""displayClock"":""67'"",""period"":2,""type"":{""name"":""STATUS_SECOND_HALF"",""state"":""in"",""completed"":false,""shortDetail"":""67'""}}},
 {""id"":""2"",""date"":""2026-12-06T20:00Z"",""competitions"":[{""competitors"":[
   {""homeAway"":""home"",""score"":""0"",""team"":{""displayName"":""Chelsea"",""shortDisplayName"":""Chelsea"",""abbreviation"":""CHE""}},
   {""homeAway"":""away"",""score"":""0"",""team"":{""displayName"":""Liverpool"",""shortDisplayName"":""Liverpool"",""abbreviation"":""LIV""}}]}],
  ""status"":{""displayClock"":""0'"",""period"":0,""type"":{""name"":""STATUS_SCHEDULED"",""state"":""pre"",""shortDetail"":""Sat, December 6th at 3:00 PM EST""}}},
 {""id"":""3"",""date"":""2026-12-06T12:30Z"",""competitions"":[{""competitors"":[
   {""homeAway"":""home"",""score"":""3"",""team"":{""displayName"":""Everton"",""shortDisplayName"":""Everton""}},
   {""homeAway"":""away"",""score"":""3"",""team"":{""displayName"":""Brentford"",""shortDisplayName"":""Brentford""}}]}],
  ""status"":{""type"":{""name"":""STATUS_FULL_TIME"",""state"":""post"",""shortDetail"":""FT""}}},
 {""id"":""4"",""date"":""2026-12-06T17:00Z"",""competitions"":[{""competitors"":[
   {""homeAway"":""home"",""team"":{""displayName"":""Wolves""}},{""homeAway"":""away"",""team"":{""displayName"":""Fulham""}}]}],
  ""status"":{""type"":{""name"":""STATUS_POSTPONED"",""state"":""post"",""shortDetail"":""Postponed""}}}]}";
            var fails = new List<string>();
            List<Match> ms = Parse(sample, "soccer/eng.1");
            if (ms.Count != 3) fails.Add("count " + ms.Count);
            else
            {
                Match a = ms[0], b = ms[1], c = ms[2];
                if (a.Home != "Arsenal" || a.Away != "Man City" || a.HomeScore != 2 || a.AwayScore != 1 || a.Clock != "67'" || a.State != "in") fails.Add("live");
                if (a.Start != new DateTime(2026, 12, 6, 15, 0, 0, DateTimeKind.Utc) || a.Start.Kind != DateTimeKind.Utc) fails.Add("date");
                if (b.State != "pre" || b.Clock != new DateTime(2026, 12, 6, 20, 0, 0, DateTimeKind.Utc).ToLocalTime().ToString("HH:mm")) fails.Add("pre");
                if (c.Clock != "FT" || c.State != "post" || c.HomeScore != 3) fails.Add("post");
                if (!Follows(a, new List<string> { "man city" }) || !Follows(a, new List<string> { "ars" }) || Follows(a, new List<string> { "man" })) fails.Add("follow");
            }
            if (ClockText("basketball", "in", "STATUS_IN_PROGRESS", 3, "4:12", "4:12 - 3rd", DateTime.UtcNow) != "Q3 4:12") fails.Add("nba clock");
            if (ClockText("basketball", "in", "STATUS_HALFTIME", 2, "0.0", "Halftime", DateTime.UtcNow) != "HT") fails.Add("halftime");
            if (Parse("{\"events\":[]}", "hockey/nhl").Count != 0 || Parse("{}", "hockey/nhl").Count != 0) fails.Add("empty");
            return (fails.Count == 0 ? "PASS" : "FAIL") + " scores parse check" + (fails.Count == 0 ? "" : ": " + string.Join(", ", fails));
        }
    }

    // ---------------------------------------------------------------- the game you're playing

    public static class GameSession
    {
        public static event Action Changed;
        public static bool Active;
        public static string Name, Mode;
        public static DateTime Since; // UTC
        public static string LastName;  // the game just closed: "Played 2 h 10 m" until LastUntil (UTC)
        public static TimeSpan LastPlayed;
        public static DateTime LastUntil;
        // The plan Games switched to when it launched this game (null: not launched with a plan), and the one it gave back afterwards.
        // Changed is raised (UI thread) when either is set. BackToPlan is set some seconds after the game quit (Active is false by then)
        public static string PlanName, BackToPlan;

        static Dispatcher ui;
        static DispatcherTimer tick, after;
        static int pid;
        static string exe;
        public static string Exe { get { return Active ? exe : null; } } // the game's file (its icon gives the pill its colour)
        static DateTime modeAt;
        static bool reading, outside; // outside: the game isn't from a library; once it has closed, Games offers to add it (GameLib.Offer)
        static readonly int own = Native.Pid;

        public static void Start()
        {
            if (ui != null) return;
            ui = App.Wpf.Dispatcher;
            Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) Look(); };
            // (also every 5 s: a game can go fullscreen, or quit in the background, without the front window changing)
            tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
            tick.Tick += (s, e) => Look();
            tick.Start();
            after = new DispatcherTimer();
            after.Tick += (s, e) => { after.Stop(); Tell(); };
            Look();
        }

        static void Look()
        {
            if (Active)
            {
                if (Native.ProcessPath(pid) == exe) { if (DateTime.UtcNow - modeAt >= TimeSpan.FromSeconds(30)) Read(false); return; } // (same exe: the pid wasn't reused)
                End();
            }
            int p;
            IntPtr fg = Native.GetForegroundWindow();
            Native.GetWindowThreadProcessId(fg, out p);
            if (p == 0 || p == own) return;
            string path = Native.ProcessPath(p);
            if (path == null) return;
            Game g = GameLib.All.FirstOrDefault(x => !string.IsNullOrEmpty(x.Folder) && path.StartsWith(x.Folder.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));
            // Not from your libraries: only an exclusive-fullscreen game (Windows' Direct3D state), not fullscreen video or an overlay over one (as in Focus)
            if (g == null && !(Glass.Focus.Gaming() && Native.FullscreenInFront() && (Native.GetWindowLong(fg, Native.GWL_EXSTYLE) & (0x80000 | 0x20 | 0x80 | 0x8000000)) == 0)) return;
            pid = p; exe = path;
            Active = true;
            Since = DateTime.UtcNow;
            Name = g != null ? g.Name : Path.GetFileNameWithoutExtension(path);
            Mode = null;
            outside = g == null;
            Read(g == null);
            Tell();
        }

        static void End()
        {
            TimeSpan played = DateTime.UtcNow - Since;
            if (played > TimeSpan.FromMinutes(2))
            {
                LastName = Name; LastPlayed = played; LastUntil = DateTime.UtcNow.AddSeconds(15);
                after.Interval = TimeSpan.FromSeconds(15.1); // (tells the pill when "Played ..." is over)
                after.Start();
            }
            string leftExe = exe, leftName = Name; bool learn = outside;
            Active = false; Name = null; Mode = null; pid = 0; exe = null;
            Tell();
            if (learn) GameLib.Offer(leftExe, leftName, played);
        }

        // Off the UI thread: G-Helper's mode (its config file) and, for a game not in your libraries, its friendly name
        static void Read(bool name)
        {
            if (reading) return;
            reading = true;
            modeAt = DateTime.UtcNow;
            int forPid = pid;
            string path = exe;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                string mode = StatusMenus.PowerMode(), nice = null;
                if (name)
                    try { var v = System.Diagnostics.FileVersionInfo.GetVersionInfo(path); nice = !string.IsNullOrWhiteSpace(v.ProductName) ? v.ProductName.Trim() : !string.IsNullOrWhiteSpace(v.FileDescription) ? v.FileDescription.Trim() : null; }
                    catch { }
                ui.BeginInvoke(new Action(() =>
                {
                    reading = false;
                    if (!Active || pid != forPid) return;
                    bool changed = mode != Mode || (nice != null && nice != Name);
                    Mode = mode;
                    if (nice != null) Name = nice;
                    if (changed) Tell();
                }));
            });
        }

        static void Tell() { if (Changed != null) Changed(); }

        // From any thread (Games' launch and restore threads, GpuMemory)
        static void Post(Action a) { if (ui != null) ui.BeginInvoke(a); }
        internal static void PlanSwitched(string name) { Post(() => { PlanName = name; BackToPlan = null; Tell(); }); }
        internal static void PlanRestored(string name) { Post(() => { PlanName = null; BackToPlan = name; Tell(); }); }
    }

    // ---------------------------------------------------------------- Spotlight rows for the above (from Actions.Answer)

    public static partial class Actions
    {
        public static Hit LiveHit(string q)
        {
            string t = q.Trim();
            if (Regex.IsMatch(t, @"^(stopwatch|sw)$", RegexOptions.IgnoreCase))
                return new Hit { Name = "Start a stopwatch", Detail = "Counts up in the menu bar", Glyph = "", Score = 1000, Run = LapWatch.Start };
            Match m = Regex.Match(t, @"^(un)?follow\s+(.+)$", RegexOptions.IgnoreCase);
            if (!m.Success) return null;
            string team = m.Groups[2].Value.Trim();
            if (m.Groups[1].Success)
            {
                string had = Scores.Followed.FirstOrDefault(x => x.Equals(team, StringComparison.OrdinalIgnoreCase));
                if (had == null) return null;
                return new Hit { Name = "Stop following " + had, Detail = "No more live scores for them", Glyph = "", Score = 1000, Run = () => Scores.Unfollow(had) };
            }
            return new Hit { Name = "Follow " + team, Detail = "Live score in the menu bar when they play (team name as ESPN writes it)", Glyph = "", Score = 1000, Run = () => Scores.Follow(team) };
        }
    }
}
