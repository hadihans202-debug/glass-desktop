// Focus modes (Control Center > Focus, or the Focus menu): Do Not Disturb, Work, Gaming and Sleep each let through banners
// only from the apps allowed for it (none by default in Do Not Disturb); incoming calls always ring. Blocked notifications
// still wait in Notification Center. Reminders and timers you set yourself always show (except in Do Not Disturb for
// reminders). Each mode can turn on by itself: Gaming while a game runs, the others on a schedule (days + times), off by
// default; a mode you turn off yourself stays off until its next scheduled start (or the game ends).
using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public static class Focus
    {
        static readonly string[] Modes = { "", "dnd", "work", "gaming", "sleep" };
        static readonly Dictionary<string, string> Defaults = new Dictionary<string, string>
        {
            { "dnd", "" }, { "work", "Slack|WhatsApp|Google Chrome" }, { "gaming", "Discord|WhatsApp" }, { "sleep", "" },
        };
        static string editing; // the mode whose apps the menu is showing, or null

        public static string Mode
        {
            get { return Notify.Dnd ? "dnd" : Settings.Get("focus", ""); }
            set
            {
                if (value != "gaming" && Settings.Get("focus_auto", "") == "game") gameDismissed = true; // (stays off until that game ends)
                if (value == "") MarkWindowsDone(DateTime.Now); // (and a schedule doesn't switch it straight back on)
                Set(value, "");
            }
        }

        // auto: "" (you), "game", or the schedule window that turned it on ("work@202612140900")
        static void Set(string value, string auto)
        {
            string was = Mode;
            if (was == "" && value != "") HeldCount = 0; // (a new focus starts counting afresh)
            Notify.Dnd = value == "dnd";
            Settings.Set("focus", value == "dnd" ? "" : value);
            Settings.Set("focus_auto", auto);
            SetUntil(null);
            if (was != value && Changed != null) Changed(); // (every change goes through here, on the UI thread)
        }

        // Raised on the UI thread when the mode changes: on, off or switched (NowBar's island)
        public static event Action Changed;

        // Notifications this focus held back (no banner): kept after it ends, until the next focus starts. In memory only.
        public static int HeldCount { get; private set; }
        internal static void Count(IEnumerable<Note> fresh) { if (Mode != "") HeldCount += fresh.Count(x => !Allows(x)); }

        // ---------------------------------------------------------- Focus that ends on its own
        // The end is saved (UTC ticks) so a restart keeps it; a timer checks the clock (not a countdown: sleep doesn't stall it)

        public static DateTime? Until
        {
            get { long t; return long.TryParse(Settings.Get("focus_until", ""), out t) && t > 0 ? new DateTime(t, DateTimeKind.Utc).ToLocalTime() : (DateTime?)null; }
        }

        static System.Windows.Threading.DispatcherTimer ender;
        static Focus() { if (App.Wpf != null) App.Wpf.Dispatcher.BeginInvoke(new Action(() => { Arm(); StartAuto(); })); } // after a restart (Glass touches Focus at once)

        // since: when the countdown began (the hero card's ring); kept when the end is only pushed later (+30 min)
        static void SetUntil(DateTime? end, bool keepSince = false)
        {
            Settings.Set("focus_until", end == null ? "" : end.Value.ToUniversalTime().Ticks.ToString());
            if (!keepSince) Settings.Set("focus_since", end == null ? "" : DateTime.UtcNow.Ticks.ToString());
            Arm();
        }

        static void Arm()
        {
            DateTime? end = Until;
            if (end == null) { if (ender != null) ender.Stop(); return; }
            if (DateTime.Now >= end.Value || Mode == "") { Set("", ""); return; } // (clears the end and stops the timer)
            if (ender == null)
            {
                ender = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(20) };
                ender.Tick += (s, e) => Arm();
            }
            ender.Start();
        }

        // "For 1 hour", "Until this evening" (6 PM; 9 PM once it's past 6; not offered after 9), "Until tomorrow morning" (the next 8 AM)
        public static DateTime? EndFor(string choice, DateTime now)
        {
            switch (choice)
            {
                case "hour": return now.AddHours(1);
                case "evening": return now.Hour < 18 ? now.Date.AddHours(18) : now.Hour < 21 ? now.Date.AddHours(21) : (DateTime?)null;
                case "morning": return now.Date.AddHours(now.Hour < 8 ? 8 : 32);
                default: return null;
            }
        }

        static string When(DateTime t) { return (t.Date == DateTime.Today ? "" : "tomorrow, ") + t.ToString("t", System.Globalization.CultureInfo.CurrentCulture); }

        public static string TimerCheck()
        {
            DateTime d = new DateTime(2026, 12, 5);
            bool ok = EndFor("hour", d.AddHours(18.5)) == d.AddHours(19.5) && EndFor("hour", d.AddHours(23.5)) == d.AddHours(24.5)
                && EndFor("evening", d.AddHours(10)) == d.AddHours(18) && EndFor("evening", d.AddHours(18)) == d.AddHours(21) && EndFor("evening", d.AddHours(21)) == null
                && EndFor("morning", d.AddHours(2)) == d.AddHours(8) && EndFor("morning", d.AddHours(8)) == d.AddHours(32) && EndFor("morning", d.AddHours(23.9)) == d.AddHours(32);
            // schedules (2026-12-11 is a Friday), their wording, and what counts as a call
            DateTime st, en;
            Sched work = ParseSched("1|1111100|540|1020"), sleep = ParseSched("1|1111111|1380|420"), fri = ParseSched("1|0000100|1380|420");
            bool sched = work != null && sleep != null && fri != null && ParseSched("junk") == null && ParseSched("1|11|1|2") == null
                && FormatSched(work) == "1|1111100|540|1020"
                && Window(work, d.AddDays(6).AddHours(10), out st, out en) && en == d.AddDays(6).AddHours(17) && !Window(work, d.AddDays(7).AddHours(10), out st, out en)
                && !Window(work, d.AddDays(6).AddHours(17), out st, out en)
                && Window(sleep, d.AddDays(7).AddHours(2), out st, out en) && st == d.AddDays(6).AddHours(23) && en == d.AddDays(7).AddHours(7) && !Window(sleep, d.AddDays(7).AddHours(22), out st, out en)
                && Window(fri, d.AddDays(7).AddHours(2), out st, out en) && !Window(fri, d.AddDays(8).AddHours(2), out st, out en)
                && Describe(work) == "9–5 weekdays" && Describe(sleep) == "11 PM–7 AM daily" && Describe(ParseSched("1|0000011|570|1020")) == "9:30–5 weekends"
                && Describe(ParseSched("1|1010000|0|60")) == "12 AM–1 AM Mo We";
            bool calls = IsCall("Phone Link", "Incoming call", "Alex") && IsCall("WhatsApp", "Alex is calling you", null) && !IsCall("Phone Link", "Missed call", "Alex")
                && !IsCall("Slack", "New message", "call me later") && !IsCall("WhatsApp", "Mum", "Got a call from the school")
                && !IsCall("Messages", "Sam", "I'm calling you later") && IsCall("Teams", "Alex is calling", null);
            // turned off at 11:30 PM with Do Not Disturb (10 PM-7 AM) and Sleep (11 PM-7 AM) both on: both stay off until 7 AM,
            // and windows that ended are dropped when the next is added
            DateTime night = d.AddHours(23.5), morning = d.AddDays(1).AddHours(7);
            string done = DoneAdd("", "dnd@" + d.AddHours(22).ToString("yyyyMMddHHmm"), morning, night);
            done = DoneAdd(done, "sleep@" + d.AddHours(23).ToString("yyyyMMddHHmm"), morning, night);
            string next = DoneAdd(done, "work@" + d.AddDays(1).AddHours(9).ToString("yyyyMMddHHmm"), d.AddDays(1).AddHours(17), d.AddDays(1).AddHours(9));
            bool off = DoneHas(done, "dnd@" + d.AddHours(22).ToString("yyyyMMddHHmm")) && DoneHas(done, "sleep@" + d.AddHours(23).ToString("yyyyMMddHHmm"))
                && !DoneHas(done, "work@x") && !next.Contains("dnd@") && !next.Contains("sleep@") && next.Contains("work@")
                && DoneHas("dnd@" + d.AddHours(22).ToString("yyyyMMddHHmm"), "dnd@" + d.AddHours(22).ToString("yyyyMMddHHmm")); // (an older single key still counts)
            double half = Left(d.AddHours(2), d.AddHours(1), d);
            ok = ok && sched && calls && off && Math.Abs(half - 0.5) < 1e-9 && Left(d.AddHours(1), d.AddHours(3), null) == 0;
            return (ok ? "PASS" : "FAIL") + " focus timer check: 1 hour, this evening (6 PM / 9 PM / none), next 8 AM, schedules, overlapping ones stay off, calls ring";
        }

        public static string Name(string m)
        {
            switch (m) { case "dnd": return "Do Not Disturb"; case "work": return "Work"; case "gaming": return "Gaming"; case "sleep": return "Sleep"; default: return "Off"; }
        }

        static string Glyph(string m)
        {
            switch (m) { case "dnd": return ""; case "work": return ""; case "gaming": return ""; case "sleep": return ""; default: return ""; }
        }

        static List<string> Allowed(string mode)
        {
            return Settings.Get("focus_" + mode, Defaults[mode]).Split('|').Where(x => x.Length > 0).ToList();
        }

        // Does this notification get a banner in the current mode?
        public static bool Allows(Note x) { return !WindowsQuiet() && (IsCall(x.App, x.Title, x.Body) || Allows(Mode, x.App, Allowed)); }

        // An incoming call (Phone Link, WhatsApp, Teams…): always rings, whatever the mode. A missed one doesn't.
        static readonly System.Text.RegularExpressions.Regex CallText = new System.Text.RegularExpressions.Regex(
            @"^incoming (voice |video )?call\b|\bis calling( you)?$", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
        // (title and body apart, anchored: a chat line like "Got a call from the school" isn't a call)
        internal static bool IsCall(string app, string title, string body)
        {
            string t = (title ?? "").Trim(), b = (body ?? "").Trim();
            if ((t + " " + b).IndexOf("missed", StringComparison.OrdinalIgnoreCase) >= 0) return false;
            return CallText.IsMatch(t) || CallText.IsMatch(b);
        }

        [System.Runtime.InteropServices.DllImport("ntdll.dll")] static extern int NtQueryWnfStateData(ref ulong name, IntPtr type, IntPtr scope, out uint stamp, byte[] buf, ref uint size);

        // Windows' own Do Not Disturb (or a Focus rule like "while playing a game"): no banners, as Windows' own would
        // show none (they still land in Notification Center). Windows' quiet-hours state; unreadable counts as off.
        public static bool WindowsQuiet()
        {
            try
            {
                ulong name = 0x0D83063EA3BF1C75UL; // WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED: 0 off, else a quiet profile
                uint stamp, size = 4;
                var b = new byte[4];
                return NtQueryWnfStateData(ref name, IntPtr.Zero, IntPtr.Zero, out stamp, b, ref size) == 0 && size >= 4 && BitConverter.ToInt32(b, 0) != 0;
            }
            catch { return false; }
        }

        public static bool Allows(string mode, string app, Func<string, List<string>> list)
        {
            if (mode == "") return true;
            return list(mode).Any(a => string.Equals(a, app, StringComparison.OrdinalIgnoreCase));
        }

        public static string Check()
        {
            bool bars = ShareBar.IsMatch("meet.google.com is sharing your screen.") && ShareBar.IsMatch("Sharing control bar | Microsoft Teams") && !ShareBar.IsMatch("Shared documents - Google Chrome");
            Func<string, List<string>> l = m => m == "work" ? new List<string> { "Slack" } : new List<string>();
            bool ok = Allows("", "Discord", l) && !Allows("dnd", "Slack", l) && Allows("work", "slack", l) && !Allows("work", "Discord", l) && !Allows("sleep", "Slack", l);
            bool fullscreen = !ShellFullscreen(2) && ShellFullscreen(3) && !ShellFullscreen(5);
            bool overlay = OverlayStyle(0x8080080) && OverlayStyle(0x8 | 0x80000 | 0x20) && !OverlayStyle(0x8) && !OverlayStyle(0x100);
            return (ok && bars && fullscreen && overlay ? "PASS" : "FAIL") + " focus filter check (share-bar titles, game overlays)";
        }

        // ---------------------------------------------------------- automatic pauses (on top of the mode)

        // Why banners are waiting right now, or null: a game in front (fullscreen or windowed: anything from your Steam,
        // Epic or Xbox game folders), another fullscreen app, or you're sharing your screen. They still land in
        // Notification Center. What can be seen reliably: Zoom's and Teams' share toolbars, a browser's "… is sharing
        // your screen/window/tab" bar (Meet, Discord web…), and Windows projecting to another display. Discord's own app can't be seen.
        public static string Held()
        {
            return GameHold() ?? (Sharing() ? "you're sharing your screen" : null);
        }

        // A fullscreen game or video in front: by its window, or Windows' own "busy / Direct3D fullscreen" state
        // (exclusive-fullscreen games can slip past the window check). The menu bar, dock and HUD use this too:
        // anything of Glass drawing over a fullscreen game can knock it out of fullscreen or make it hitch.
        static DateTime shellAt;
        static bool shellFull;
        static IntPtr shellFor, lastFull;
        static readonly int own = Native.Pid;
        public static bool Fullscreen()
        {
            int pid;
            IntPtr fg = Native.GetForegroundWindow();
            Native.GetWindowThreadProcessId(fg, out pid);
            if (pid == own) { Took(fg, "a Glass window", 0); return false; } // (Glass's own Apps grid / Mission Control aren't a game)
            if (Native.FullscreenInFront()) { lastFull = fg; return true; } // (cheap: checked every time, so F11 / Alt+Enter count at once)
            if (GameBorderless(fg)) { lastFull = fg; return true; } // (one of your games, borderless, whatever its size)
            // An overlay over the game took the front (Discord's in-game notification, Steam / NVIDIA / Game Bar): the game is
            // still what you see. Read as "game left", the bar, dock and banners came up over it and knocked it out of fullscreen.
            int ex = Native.GetWindowLong(fg, Native.GWL_EXSTYLE);
            bool gameShown = lastFull != IntPtr.Zero && Native.IsWindow(lastFull) && Native.IsWindowVisible(lastFull) && !Native.IsIconic(lastFull);
            if (fg == IntPtr.Zero && gameShown) { GiveBack(); return true; }
            gaveBackLogged = false;
            // The fullscreen window itself, windowed again, is never an overlay over itself: Electron apps (Claude, Discord) are
            // layered, so after leaving fullscreen they read as one and the bar and dock stayed away until another app came up
            bool overlay = OverlayStyle(ex) && fg != lastFull;
            if (overlay && gameShown) { Took(fg, Native.ClassOf(fg) + " " + System.IO.Path.GetFileName(Native.ProcessPath(pid) ?? ""), ex); return true; }
            if (!overlay && lastFull != IntPtr.Zero) // (a real app in front, or the game windowed again: the game was left)
            {
                // logged so a window that pops over a game and isn't caught here can be named (class, exe, style: no titles)
                if (gameShown) Log.Write("left fullscreen for " + Native.ClassOf(fg) + " " + System.IO.Path.GetFileName(Native.ProcessPath(pid) ?? "") + " ex=0x" + ex.ToString("X"));
                lastFull = IntPtr.Zero;
            }
            if (fg != shellFor || (DateTime.UtcNow - shellAt).TotalMilliseconds >= 250) // (Windows' state costs ~0.2 ms and the dock asks many times a second; a new front window asks again)
            {
                int state;
                shellFull = Native.SHQueryUserNotificationState(out state) == 0 && ShellFullscreen(state);
                shellAt = DateTime.UtcNow;
                shellFor = fg;
            }
            return shellFull;
        }

        // Nothing in front while the game still shows: Discord's in-game notification took the front and went away without
        // handing it back, so the game stood frozen with the cursor showing until clicked. Windows lets anyone set the
        // front when nobody has it, so it goes back to the game (tried once a second; logged once each time).
        // Names (once per window) what took the front while the game still showed: that took the game's keyboard and mouse
        static IntPtr tookLogged;
        static void Took(IntPtr fg, string what, int ex)
        {
            if (fg == tookLogged || lastFull == IntPtr.Zero || !Native.IsWindowVisible(lastFull) || Native.IsIconic(lastFull)) return;
            tookLogged = fg;
            Log.Write("took the front over the game: " + what + " ex=0x" + ex.ToString("X"));
        }

        static DateTime gaveBackAt;
        static bool gaveBackLogged;
        static void GiveBack()
        {
            if ((DateTime.UtcNow - gaveBackAt).TotalSeconds < 1) return;
            gaveBackAt = DateTime.UtcNow;
            bool ok = Native.SetForegroundWindow(lastFull);
            if (!gaveBackLogged) Log.Write("nothing was in front over the game: gave it the front back" + (ok ? "" : " (Windows refused)"));
            gaveBackLogged = true;
        }

        // The app in front is one of your games (its exe is in a Steam / Epic / Xbox library folder, or is a game you added)
        static bool GameInFront()
        {
            int pid; Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
            string exe = Native.ProcessPath(pid);
            return exe != null && GameLib.All.Any(g => InGameFolder(exe, g.Folder) || string.Equals(exe, g.Launch, StringComparison.OrdinalIgnoreCase));
        }

        // A game from the Games list in front with a borderless window (the process looked up again at most every 2 s: the Dock asks many times a second)
        static IntPtr gameFor;
        static bool gameIs;
        static DateTime gameAt;
        static bool GameBorderless(IntPtr fg)
        {
            if (fg == IntPtr.Zero || !Native.Borderless(Native.GetWindowLong(fg, Native.GWL_STYLE), Native.GetWindowLong(fg, Native.GWL_EXSTYLE))) return false;
            if (fg != gameFor || (DateTime.UtcNow - gameAt).TotalSeconds >= 2) { gameFor = fg; gameAt = DateTime.UtcNow; gameIs = GameInFront(); }
            return gameIs;
        }

        // A game in front: exclusive fullscreen, or a game from your libraries. Fullscreen video (VLC, a browser) is not
        // one, so the volume HUD still shows over it (Glass hides Windows' own popup, so without it there was nothing).
        public static bool Gaming()
        {
            int state;
            if (Native.SHQueryUserNotificationState(out state) == 0 && ShellFullscreen(state)) return true;
            if (GameInFront()) return true;
            // an overlay in front of a fullscreen game (Discord's in-game notification): still the game, so no Glass HUD over it
            IntPtr fg = Native.GetForegroundWindow(); // (or nothing in front of it at all)
            return (fg == IntPtr.Zero || OverlayStyle(Native.GetWindowLong(fg, Native.GWL_EXSTYLE))) && Fullscreen();
        }

        public static string GameHold()
        {
            if (Fullscreen()) return "a fullscreen app is in front";
            return GameInFront() ? "you're playing" : null;
        }

        static bool InGameFolder(string exe, string folder)
        {
            return exe != null && !string.IsNullOrEmpty(folder) &&
                exe.StartsWith(folder.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase);
        }

        // Check background games too, including when the desktop is locked.
        public static bool GameInSession()
        {
            if (GameHold() != null) return true;
            return AnyGameRunning(GameLib.All.Select(g => g.Folder).Where(f => !string.IsNullOrEmpty(f)).ToArray());
        }

        // A process running from one of these game folders (safe off the UI thread)
        static bool AnyGameRunning(string[] folders)
        {
            if (folders.Length == 0) return false;
            var processes = System.Diagnostics.Process.GetProcesses();
            try
            {
                foreach (var process in processes)
                {
                    string exe = Native.ProcessPath(process.Id);
                    if (folders.Any(folder => InGameFolder(exe, folder))) return true;
                }
                return false;
            }
            finally { foreach (var process in processes) process.Dispose(); }
        }

        // See-through / click-through / tool / no-activate: an overlay drawn over a game, not an app you switched to
        // (not "always on top" too: NVIDIA's overlay here is 0x8080080, without it)
        static bool OverlayStyle(int ex) { return (ex & (0x80000 | 0x20 | 0x80 | 0x8000000)) != 0; }

        // Windows can still report fullscreen when a small overlay owns the foreground.
        // QUNS_RUNNING_D3D_FULL_SCREEN only: this PC reports QUNS_BUSY (2) at a plain desktop, which held every banner
        static bool ShellFullscreen(int state) { return state == 3; }

        static readonly System.Text.RegularExpressions.Regex ShareBar = new System.Text.RegularExpressions.Regex(
            @"is sharing (your screen|a window|this tab|a tab|your entire screen)|sharing control bar|sharing toolbar|zoom share", System.Text.RegularExpressions.RegexOptions.IgnoreCase);

        public static bool Sharing()
        {
            bool found = false;
            Native.EnumWindows((h, l) =>
            {
                if (!Native.IsWindowVisible(h)) return true;
                string cls = Native.ClassOf(h);
                if (cls.StartsWith("ZPFloatToolbar") || ShareBar.IsMatch(Native.Title(h) ?? "")) { found = true; return false; }
                return true;
            }, IntPtr.Zero);
            return found || Native.Projecting();
        }

        // Apps that send notifications: every app Glass has seen notify (its banner list), plus what's in the list now
        static List<string> Apps()
        {
            var names = new List<string>();
            foreach (string aumid in Settings.Get("banners_off", "").Split('|').Where(x => x.Length > 0))
            {
                AppEntry a = Catalog.Apps.FirstOrDefault(x => x.Matches(null, aumid));
                if (a != null) names.Add(a.Name);
            }
            names.AddRange(Notify.Current.Select(n => n.App));
            names.AddRange(Defaults.Values.SelectMany(v => v.Split('|')));
            return names.Where(n => !string.IsNullOrWhiteSpace(n)).Distinct(StringComparer.OrdinalIgnoreCase).OrderBy(n => n, StringComparer.CurrentCultureIgnoreCase).ToList();
        }

        public static void Open() { editing = null; Dropdown.Toggle("focus", null, 300, Menu); }

        internal static void Menu(Dropdown d) // (CcPerf opens it too)
        {
            if (editing != null) { Edit(d); return; }
            string now = Mode;
            int waiting = Notify.Current.Count;
            d.Add(Dropdown.Header("Focus", waiting > 0 ? Dropdown.Text(waiting + (waiting == 1 ? " notification" : " notifications") + " waiting", 11.5, Theme.Secondary, false) : null));
            string hero = now == "" ? "dnd" : now; // (off: Do Not Disturb, ready to turn on)
            d.Add(Hero(d, now, hero));
            var tiles = new UniformGrid { Columns = 3, Margin = new Thickness(3, 2, 3, 2) };
            foreach (string m in Modes.Where(x => x != "" && x != hero)) tiles.Children.Add(Tile(d, m));
            d.Add(tiles);
            d.Add(AllowedRow(d, hero));
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Info("Blocked notifications wait in Notification Center."));
        }

        // ---------------------------------------------------------- v3 pieces

        static Color Tint(string m) { switch (m) { case "work": return IconColors.Teal; case "gaming": return IconColors.Green; case "sleep": return IconColors.Blue; default: return IconColors.Indigo; } }
        static Color Tint2(string m) { switch (m) { case "work": return IconColors.Blue; case "gaming": return IconColors.Teal; case "sleep": return IconColors.Indigo; default: return IconColors.Purple; } }
        static Brush Gradient(string m)
        {
            var b = new LinearGradientBrush(Tint(m), Tint2(m), new Point(0, 0), new Point(1, 1));
            b.Freeze();
            return b;
        }

        static DateTime? Since
        {
            get { long t; return long.TryParse(Settings.Get("focus_since", ""), out t) && t > 0 ? new DateTime(t, DateTimeKind.Utc).ToLocalTime() : (DateTime?)null; }
        }

        // What's left of the countdown, 1 (just started) to 0 (ending)
        internal static double Left(DateTime end, DateTime now, DateTime? since)
        {
            double total = (end - (since ?? now)).TotalSeconds;
            return total <= 0 ? 0 : Math.Max(0, Math.Min(1, (end - now).TotalSeconds / total));
        }

        static string Status(string now, DateTime? end, string auto, DateTime clock)
        {
            if (now == "") return "off";
            if (auto == "game") return "on · while you play";
            if (end != null) return "on · ends " + When(end.Value) + " (" + LogoMenu.Uptime(end.Value - clock) + ")";
            return auto.Length > 0 ? "on · by its schedule" : "on";
        }

        // A ring's arc from the top, clockwise, f of the way round (drawn in a size x size box)
        static Geometry Arc(double size, double th, double f)
        {
            if (f <= 0.001) return null;
            double r = (size - th) / 2, c = size / 2;
            Geometry g;
            if (f >= 0.999) g = new EllipseGeometry(new Point(c, c), r, r);
            else
            {
                double a = f * 2 * Math.PI;
                var fig = new PathFigure { StartPoint = new Point(c, c - r) };
                fig.Segments.Add(new ArcSegment(new Point(c + r * Math.Sin(a), c - r * Math.Cos(a)), new Size(r, r), 0, f > 0.5, SweepDirection.Clockwise, true));
                var pg = new PathGeometry(); pg.Figures.Add(fig); g = pg;
            }
            g.Freeze();
            return g;
        }

        static readonly System.Windows.Threading.DispatcherTimer heroTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(15) };
        static Action heroUpdate;
        static void StopHero(object s, EventArgs e) { heroTimer.Stop(); heroUpdate = null; }

        // The mode that's on (or Do Not Disturb, off): its colour, a countdown ring round its icon, its state, two or three chips
        static FrameworkElement Hero(Dropdown d, string now, string m)
        {
            bool on = now != "";
            Brush ink = on ? Brushes.White : Theme.Primary;
            Brush soft = on ? (Brush)new SolidColorBrush(Color.FromArgb(225, 255, 255, 255)) : Theme.Secondary;
            const double R = 48, T = 3;
            var ring = new Grid { Width = R, Height = R, Margin = new Thickness(0, 0, 12, 0), VerticalAlignment = VerticalAlignment.Center };
            ring.Children.Add(new Ellipse { Width = R - 10, Height = R - 10, Fill = on ? (Brush)new SolidColorBrush(Color.FromArgb(60, 255, 255, 255)) : Theme.FillHover });
            ring.Children.Add(Dropdown.Glyph(Glyph(m), 17, ink));
            if (on) ring.Children.Add(new Ellipse { Stroke = new SolidColorBrush(Color.FromArgb(70, 255, 255, 255)), StrokeThickness = T });
            var arc = new Path { Width = R, Height = R, Stroke = Brushes.White, StrokeThickness = T, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
            ring.Children.Add(arc);
            var sub = Dropdown.Text("", 11.5, soft, false);
            Action update = () =>
            {
                string cur = Mode;
                DateTime? end = Until;
                sub.Text = Status(cur, end, Settings.Get("focus_auto", ""), DateTime.Now);
                arc.Data = cur != "" && end != null ? Arc(R, T, Left(end.Value, DateTime.Now, Since)) : null; // (render only: the ring's box doesn't change)
            };
            update();
            var chips = new UniformGrid { Rows = 1, Margin = new Thickness(-3, 10, -3, 0) }; // (one row of equal chips across the card: they wrapped raggedly beside the ring)
            if (on)
            {
                bool timed = Until != null;
                chips.Children.Add(Chip(timed ? "+30 min" : "For 1 hour", true, () => { DateTime? e = Until; SetUntil(e != null ? e.Value.AddMinutes(30) : DateTime.Now.AddHours(1), e != null); d.Rebuild(); }));
                chips.Children.Add(Chip("Turn off", true, () => { Mode = ""; d.Rebuild(); }));
                heroUpdate = update;
                heroTimer.Tick -= HeroTick;
                heroTimer.Tick += HeroTick;
                heroTimer.Start();
                d.Closed -= StopHero;
                d.Closed += StopHero;
            }
            else
            {
                StopHero(null, null);
                chips.Children.Add(Chip("Turn on", false, () => { Mode = "dnd"; d.Rebuild(); }));
                chips.Children.Add(Chip("1 hour", false, () => { Mode = "dnd"; SetUntil(EndFor("hour", DateTime.Now)); d.Rebuild(); }));
                string c = EndFor("evening", DateTime.Now) != null ? "evening" : "morning";
                chips.Children.Add(Chip("Until " + EndFor(c, DateTime.Now).Value.ToString("h tt", System.Globalization.CultureInfo.InvariantCulture), false, () => { Mode = "dnd"; SetUntil(EndFor(c, DateTime.Now)); d.Rebuild(); }));
            }
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(Name(m), 14, ink, true));
            text.Children.Add(sub);
            var dp = new DockPanel();
            DockPanel.SetDock(ring, System.Windows.Controls.Dock.Left);
            dp.Children.Add(ring);
            dp.Children.Add(text);
            var card = new StackPanel();
            card.Children.Add(dp);
            card.Children.Add(chips);
            return new Border { CornerRadius = new CornerRadius(14), Background = on ? Gradient(m) : Theme.Fill, Padding = new Thickness(10, 10, 10, 10), Margin = new Thickness(4, 2, 4, 6), Child = card };
        }

        static void HeroTick(object s, EventArgs e) { if (heroUpdate != null) heroUpdate(); }

        // Control Center's Focus tile, unfolded: the same modes, colours and wording as this menu (v3). Each mode with its
        // coloured icon; the one that's on lit, with its state ("on · ends 9 PM (1 h 20 m)", "on · while you play"); the others
        // with their schedule ("9–5 weekdays", "with games", "No schedule"). Click turns a mode on, or the lit one off.
        internal static void CcRows(Panel list, Action changed)
        {
            string now = Mode;
            foreach (string m in Modes.Where(x => x != ""))
            {
                string mode = m;
                bool on = now == m;
                string detail = on ? Status(now, Until, Settings.Get("focus_auto", ""), DateTime.Now).Replace("on · ", "") : Describe(m);
                Border row = Dropdown.Row(null, Name(m), detail, false, () => { Mode = on ? "" : mode; changed(); });
                var dp = (DockPanel)row.Child;
                var icon = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(13), Margin = new Thickness(0, 0, 10, 0),
                    Background = on ? Gradient(m) : Theme.FillHover, Child = Dropdown.Glyph(Glyph(m), 12, on ? Brushes.White : Theme.Primary) };
                DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
                dp.Children.Insert(0, icon);
                foreach (TextBlock t in dp.Children.OfType<TextBlock>()) t.TextTrimming = TextTrimming.CharacterEllipsis;
                row.ToolTip = on ? "Click to turn " + Name(m) + " off" : "Click to turn " + Name(m) + " on";
                list.Children.Add(row);
            }
        }

        static Border Chip(string text, bool onColour, Action click)
        {
            Brush bg = onColour ? (Brush)new SolidColorBrush(Color.FromArgb(56, 255, 255, 255)) : Theme.FillHover;
            var label = Dropdown.Text(text, 11.5, onColour ? Brushes.White : Theme.Primary, true);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            label.VerticalAlignment = VerticalAlignment.Center;
            var b = new Border { Height = 28, CornerRadius = new CornerRadius(14), Padding = new Thickness(8, 0, 8, 1), Margin = new Thickness(3, 0, 3, 0), Background = bg, Cursor = Cursors.Hand, Child = label };
            b.MouseEnter += (s, e) => b.Opacity = 0.82;
            b.MouseLeave += (s, e) => b.Opacity = 1;
            Motion.SpringPress(b);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
            return b;
        }

        // Another mode: its coloured icon, name and schedule. Click turns it on; hold (0.5 s) or right-click edits it.
        static FrameworkElement Tile(Dropdown d, string m)
        {
            var icon = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(15), Background = Gradient(m), Child = Dropdown.Glyph(Glyph(m), 14, Brushes.White), HorizontalAlignment = HorizontalAlignment.Center };
            var name = Dropdown.Text(Name(m), 12, Theme.Primary, true);
            name.TextAlignment = TextAlignment.Center; name.TextWrapping = TextWrapping.Wrap; name.HorizontalAlignment = HorizontalAlignment.Center; name.Margin = new Thickness(0, 5, 0, 0);
            var when = Dropdown.Text(Describe(m), 10.5, Theme.Secondary, false);
            when.TextAlignment = TextAlignment.Center; when.TextWrapping = TextWrapping.Wrap; when.HorizontalAlignment = HorizontalAlignment.Center;
            var stack = new StackPanel();
            stack.Children.Add(icon); stack.Children.Add(name); stack.Children.Add(when);
            var tile = new Border { CornerRadius = new CornerRadius(12), Background = Theme.Fill, Padding = new Thickness(4, 9, 4, 9), Margin = new Thickness(3), Child = stack, Cursor = Cursors.Hand,
                ToolTip = "Click to turn on · hold or right-click for its schedule and apps" };
            Theme.Hover(tile, Theme.Fill);
            Motion.SpringPress(tile);
            var hold = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(500) };
            bool pressed = false;
            Action edit = () => { editing = m; d.Rebuild(); };
            hold.Tick += (s, e) => { hold.Stop(); if (!pressed) return; pressed = false; edit(); };
            tile.MouseLeftButtonDown += (s, e) => { pressed = true; hold.Start(); e.Handled = true; };
            tile.MouseLeftButtonUp += (s, e) => { hold.Stop(); e.Handled = true; if (!pressed) return; pressed = false; Mode = m; d.Rebuild(); };
            tile.MouseLeave += (s, e) => { hold.Stop(); pressed = false; };
            tile.MouseRightButtonUp += (s, e) => { e.Handled = true; edit(); };
            return tile;
        }

        // Apps whose banners get through in this mode, "+ add", and "calls always ring"
        static FrameworkElement AllowedRow(Dropdown d, string m)
        {
            var head = new DockPanel { Margin = new Thickness(10, 8, 10, 4) };
            var calls = Dropdown.Text("calls always ring", 11, Theme.Secondary, false);
            DockPanel.SetDock(calls, System.Windows.Controls.Dock.Right);
            head.Children.Add(calls);
            head.Children.Add(Dropdown.Text("Allowed while on", 11.5, Theme.Secondary, true));
            var wrap = new WrapPanel { Margin = new Thickness(9, 0, 8, 2) };
            List<string> apps = Allowed(m);
            foreach (string app in apps.Take(8)) wrap.Children.Add(AppIcon(app));
            if (apps.Count > 8) wrap.Children.Add(new Border { Height = 28, Padding = new Thickness(4, 0, 8, 0), Child = Dropdown.Text("+" + (apps.Count - 8), 11.5, Theme.Secondary, false) });
            if (apps.Count == 0) wrap.Children.Add(new Border { Height = 28, Padding = new Thickness(2, 0, 8, 0), Child = Dropdown.Text("No apps", 12, Theme.Secondary, false) });
            var add = Chip("+ add", false, () => { editing = m; d.Rebuild(); });
            add.Height = 24; add.VerticalAlignment = VerticalAlignment.Center; add.Margin = new Thickness(0, 2, 0, 2);
            wrap.Children.Add(add);
            var stack = new StackPanel();
            stack.Children.Add(head);
            stack.Children.Add(wrap);
            return stack;
        }

        static FrameworkElement AppIcon(string name)
        {
            AppEntry a = Catalog.Apps.FirstOrDefault(x => string.Equals(x.Name, name, StringComparison.OrdinalIgnoreCase));
            ImageSource img = a == null ? null : a.Icon ?? Icons.Get("shell:AppsFolder\\" + a.Id, 48);
            UIElement face = img != null ? (UIElement)new Image { Source = img, Width = 20, Height = 20 }
                : Dropdown.Text(name.Substring(0, 1).ToUpperInvariant(), 12, Theme.Primary, true);
            ((FrameworkElement)face).HorizontalAlignment = HorizontalAlignment.Center;
            ((FrameworkElement)face).VerticalAlignment = VerticalAlignment.Center;
            return new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(7), Background = Theme.FillHover, Margin = new Thickness(0, 2, 6, 2), Child = face, ToolTip = name };
        }

        // ---------------------------------------------------------- schedules: days (Monday first) and from / to (minutes)

        internal class Sched { public bool On; public bool[] Days = new bool[7]; public int From, To; }
        static readonly Dictionary<string, string> SchedDefaults = new Dictionary<string, string>
        {
            { "dnd", "0|1111111|1320|420" }, { "work", "0|1111100|540|1020" }, { "sleep", "0|1111111|1380|420" }, // (off until you turn them on)
        };

        internal static Sched ParseSched(string v)
        {
            var p = (v ?? "").Split('|');
            int from, to;
            if (p.Length != 4 || p[1].Length != 7 || p[1].Any(c => c != '0' && c != '1') || !int.TryParse(p[2], out from) || !int.TryParse(p[3], out to)
                || from < 0 || from >= 1440 || to < 0 || to >= 1440) return null;
            return new Sched { On = p[0] == "1", Days = p[1].Select(c => c == '1').ToArray(), From = from, To = to };
        }
        internal static string FormatSched(Sched s) { return (s.On ? "1" : "0") + "|" + new string(s.Days.Select(x => x ? '1' : '0').ToArray()) + "|" + s.From + "|" + s.To; }
        static Sched LoadSched(string m) { return ParseSched(Settings.Get("focus_sched_" + m, SchedDefaults[m])) ?? ParseSched(SchedDefaults[m]); }
        static void SaveSched(string m, Sched s) { Settings.Set("focus_sched_" + m, FormatSched(s)); }
        static bool GamesOn() { return Settings.Get("focus_sched_gaming", "1") == "1"; } // Gaming with games: on unless you turn it off

        // Is now inside one of its windows? A window starts on a ticked day and may run past midnight (Sleep 11 PM-7 AM).
        internal static bool Window(Sched s, DateTime now, out DateTime start, out DateTime end)
        {
            for (int back = 0; back <= 1; back++)
            {
                DateTime day = now.Date.AddDays(-back);
                start = day.AddMinutes(s.From);
                end = day.AddMinutes(s.To > s.From ? s.To : s.To + 1440);
                if (s.Days[((int)day.DayOfWeek + 6) % 7] && now >= start && now < end) return true;
            }
            start = end = DateTime.MinValue;
            return false;
        }

        static string Clock(int min, bool half)
        {
            int h = min / 60 % 24, mm = min % 60, h12 = h % 12 == 0 ? 12 : h % 12;
            return h12 + (mm > 0 ? ":" + mm.ToString("D2") : "") + (half ? (h < 12 ? " AM" : " PM") : "");
        }

        // "9–5 weekdays", "11 PM–7 AM daily", "9:30–5 weekends", "12 AM–1 AM Mo We"
        internal static string Describe(Sched s)
        {
            bool plain = s.From < 720 && s.To >= 720 && s.To > s.From && s.From >= 60; // a morning-to-afternoon day reads without AM/PM
            string times = Clock(s.From, !plain) + "–" + Clock(s.To, !plain);
            string mask = new string(s.Days.Select(x => x ? '1' : '0').ToArray());
            string[] names = { "Mo", "Tu", "We", "Th", "Fr", "Sa", "Su" };
            string days = mask == "1111111" ? "daily" : mask == "1111100" ? "weekdays" : mask == "0000011" ? "weekends" : mask == "0000000" ? "no days"
                : string.Join(" ", names.Where((n, i) => s.Days[i]));
            return times + " " + days;
        }
        static string Describe(string m)
        {
            if (m == "gaming") return GamesOn() ? "with games" : "No schedule";
            Sched s = LoadSched(m);
            return s.On ? Describe(s) : "No schedule";
        }

        // focus_done: the schedule windows already used or turned off, "mode@start~end;…". One key held only the last one, so
        // with overlapping schedules (Do Not Disturb 10 PM, Sleep 11 PM) turning off stored Sleep and Do Not Disturb came back
        // every 15 s. Windows that have ended are dropped as keys are added. (An older single "mode@start" counts until a day
        // after its start.)
        internal static string DoneAdd(string list, string key, DateTime end, DateTime now)
        {
            var keep = new List<string>();
            foreach (string e in (list ?? "").Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries))
            {
                string k = e.Split('~')[0];
                if (k == key || DoneEnd(e) < now) continue;
                keep.Add(e);
            }
            keep.Add(key + "~" + end.ToString("yyyyMMddHHmm"));
            return string.Join(";", keep);
        }
        internal static bool DoneHas(string list, string key) { return (list ?? "").Split(';').Any(e => e.Split('~')[0] == key); }
        static DateTime DoneEnd(string entry)
        {
            DateTime t;
            var parts = entry.Split('~');
            if (parts.Length > 1 && DateTime.TryParseExact(parts[1], "yyyyMMddHHmm", System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.None, out t)) return t;
            int at = parts[0].LastIndexOf('@');
            if (at >= 0 && DateTime.TryParseExact(parts[0].Substring(at + 1), "yyyyMMddHHmm", System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.None, out t)) return t.AddDays(1);
            return DateTime.MinValue;
        }

        // Turned off by you: today's windows count as done, so they don't switch it back on
        static void MarkWindowsDone(DateTime now)
        {
            foreach (string m in SchedDefaults.Keys)
            {
                DateTime st, en; Sched s = LoadSched(m);
                if (s.On && Window(s, now, out st, out en)) Settings.Set("focus_done", DoneAdd(Settings.Get("focus_done", ""), m + "@" + st.ToString("yyyyMMddHHmm"), en, now)); // (all of them: overlapping schedules each stay off)
            }
        }

        // ---------------------------------------------------------- turning on and off by itself (checked every 15 s)

        static System.Windows.Threading.DispatcherTimer autoTimer;
        static bool gameDismissed, scanning;
        static void StartAuto()
        {
            if (autoTimer != null) return;
            autoTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(15) };
            autoTimer.Tick += (s, e) => Auto();
            autoTimer.Start();
        }

        static void Auto()
        {
            try
            {
                string m = Mode, auto = Settings.Get("focus_auto", "");
                bool playing = Gaming();
                if (GamesOn() && m == "" && playing && !gameDismissed) { Set("gaming", "game"); Log.Write("focus: Gaming on (a game is in front)"); return; }
                if (!playing && (auto == "game" || gameDismissed) && !scanning) // in front or not: off once no game runs at all (the process scan is off the UI thread)
                {
                    scanning = true;
                    string[] folders = GameLib.All.Select(g => g.Folder).Where(f => !string.IsNullOrEmpty(f)).ToArray();
                    ThreadPool.QueueUserWorkItem(_ =>
                    {
                        bool any = true;
                        try { any = AnyGameRunning(folders); } catch (Exception e) { Log.Write(e); }
                        App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                        {
                            scanning = false;
                            if (any) return;
                            gameDismissed = false;
                            if (Mode == "gaming" && Settings.Get("focus_auto", "") == "game") { Set("", ""); Log.Write("focus: Gaming off (the game ended)"); }
                        }));
                    });
                }
                if (m != "") return;
                DateTime now = DateTime.Now;
                foreach (string mode in SchedDefaults.Keys)
                {
                    Sched s = LoadSched(mode); DateTime st, en;
                    if (!s.On || !Window(s, now, out st, out en)) continue;
                    string key = mode + "@" + st.ToString("yyyyMMddHHmm");
                    if (DoneHas(Settings.Get("focus_done", ""), key)) continue;
                    Set(mode, key);
                    SetUntil(en);
                    Settings.Set("focus_done", DoneAdd(Settings.Get("focus_done", ""), key, en, now));
                    Log.Write("focus: " + mode + " on by its schedule");
                    return;
                }
            }
            catch (Exception e) { Log.Write(e); }
        }

        static void Edit(Dropdown d)
        {
            string mode = editing;
            d.Add(Dropdown.Row("", Name(mode) + ": apps that can notify you", null, false, () => { editing = null; d.Rebuild(); }));
            List<string> allowed = Allowed(mode);
            d.Add(Dropdown.Section("Schedule"));
            if (mode == "gaming")
                d.Add(SwitchRow("On while a game runs", GamesOn(), v => Settings.Set("focus_sched_gaming", v ? "1" : "0")));
            else
            {
                Sched s = LoadSched(mode);
                d.Add(SwitchRow("Turn on automatically", s.On, v => { s.On = v; SaveSched(mode, s); }));
                d.Add(DaysRow(mode, s));
                d.Add(TimesRow(mode, s));
            }
            d.Add(Dropdown.Section("Apps that can notify you"));
            foreach (string app in Apps())
            {
                string name = app;
                bool on = allowed.Any(a => string.Equals(a, name, StringComparison.OrdinalIgnoreCase));
                var row = Dropdown.Row(null, name, null, false, null);
                var dp = (System.Windows.Controls.DockPanel)row.Child;
                var sw = Dropdown.Switch(on, () =>
                {
                    List<string> now = Allowed(mode).Where(a => !string.Equals(a, name, StringComparison.OrdinalIgnoreCase)).ToList();
                    if (!on) now.Add(name);
                    Settings.Set("focus_" + mode, string.Join("|", now));
                    d.Rebuild();
                });
                System.Windows.Controls.DockPanel.SetDock(sw, System.Windows.Controls.Dock.Right);
                dp.Children.Insert(0, sw);
                d.Add(row);
            }
        }

        static FrameworkElement SwitchRow(string text, bool on, Action<bool> set)
        {
            bool now = on;
            var row = Dropdown.Row(null, text, null, false, null);
            var sw = Dropdown.Switch(on, () => { now = !now; set(now); });
            DockPanel.SetDock(sw, System.Windows.Controls.Dock.Right);
            ((DockPanel)row.Child).Children.Insert(0, sw);
            return row;
        }

        // M T W T F S S: each a circle, blue when ticked; changed in place (no rebuild, nothing moves)
        static FrameworkElement DaysRow(string mode, Sched s)
        {
            var g = new UniformGrid { Columns = 7, Margin = new Thickness(8, 2, 8, 4) };
            string[] letters = { "M", "T", "W", "T", "F", "S", "S" };
            for (int i = 0; i < 7; i++)
            {
                int k = i;
                var label = Dropdown.Text(letters[i], 11.5, Theme.Primary, true);
                label.HorizontalAlignment = HorizontalAlignment.Center;
                var b = new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = label, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Center };
                Action paint = () => { b.Background = s.Days[k] ? IconColors.Brush(IconColors.Blue) : Theme.FillHover; label.Foreground = s.Days[k] ? Brushes.White : Theme.Primary; };
                paint();
                Motion.SpringPress(b);
                b.MouseLeftButtonUp += (o, e) => { e.Handled = true; s.Days[k] = !s.Days[k]; SaveSched(mode, s); paint(); };
                g.Children.Add(b);
            }
            return g;
        }

        // From and To, each with − / + in half hours
        static FrameworkElement TimesRow(string mode, Sched s)
        {
            var g = new UniformGrid { Columns = 2, Margin = new Thickness(8, 2, 8, 6) };
            g.Children.Add(Stepper("From", () => s.From, v => { s.From = v; SaveSched(mode, s); }));
            g.Children.Add(Stepper("To", () => s.To, v => { s.To = v; SaveSched(mode, s); }));
            return g;
        }

        static FrameworkElement Stepper(string name, Func<int> get, Action<int> set)
        {
            var value = Dropdown.Text(Clock(get(), true), 12.5, Theme.Primary, true);
            value.HorizontalAlignment = HorizontalAlignment.Center;
            value.MinWidth = 62; value.TextAlignment = TextAlignment.Center;
            Func<string, int, Border> step = (glyph, by) =>
            {
                var b = new Border { Width = 24, Height = 24, CornerRadius = new CornerRadius(12), Background = Theme.FillHover, Cursor = Cursors.Hand, Child = Dropdown.Glyph(glyph, 10, Theme.Primary) };
                Motion.SpringPress(b);
                b.MouseLeftButtonUp += (o, e) => { e.Handled = true; int v = ((get() + by) % 1440 + 1440) % 1440; set(v); value.Text = Clock(v, true); };
                return b;
            };
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
            row.Children.Add(step("\uE738", -30)); // minus
            row.Children.Add(value);
            row.Children.Add(step("\uE710", 30));  // plus
            var stack = new StackPanel();
            var label = Dropdown.Text(name, 11, Theme.Secondary, false);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            stack.Children.Add(label);
            stack.Children.Add(row);
            return stack;
        }
    }
}