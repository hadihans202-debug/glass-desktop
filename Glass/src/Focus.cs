// Focus modes, switched only by you (Control Center > Focus): Work, Gaming and Sleep each let through banners from
// the apps ticked for it; Do Not Disturb lets nothing through. Blocked notifications still wait in Notification
// Center. Reminders and timers you set yourself always show (except in Do Not Disturb for reminders).
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;

namespace Glass
{
    public static class Focus
    {
        static readonly string[] Modes = { "", "dnd", "work", "gaming", "sleep" };
        static readonly Dictionary<string, string> Defaults = new Dictionary<string, string>
        {
            { "work", "Slack|WhatsApp|Google Chrome" }, { "gaming", "Discord|WhatsApp" }, { "sleep", "" },
        };
        static string editing; // the mode whose apps the menu is showing, or null

        public static string Mode
        {
            get { return Notify.Dnd ? "dnd" : Settings.Get("focus", ""); }
            set { Notify.Dnd = value == "dnd"; Settings.Set("focus", value == "dnd" ? "" : value); SetUntil(null); }
        }

        // ---------------------------------------------------------- Focus that ends on its own
        // The end is saved (UTC ticks) so a restart keeps it; a timer checks the clock (not a countdown: sleep doesn't stall it)

        public static DateTime? Until
        {
            get { long t; return long.TryParse(Settings.Get("focus_until", ""), out t) && t > 0 ? new DateTime(t, DateTimeKind.Utc).ToLocalTime() : (DateTime?)null; }
        }

        static System.Windows.Threading.DispatcherTimer ender;
        static Focus() { if (App.Wpf != null) App.Wpf.Dispatcher.BeginInvoke(new Action(Arm)); } // after a restart (Glass touches Focus at once)

        static void SetUntil(DateTime? end)
        {
            Settings.Set("focus_until", end == null ? "" : end.Value.ToUniversalTime().Ticks.ToString());
            Arm();
        }

        static void Arm()
        {
            DateTime? end = Until;
            if (end == null) { if (ender != null) ender.Stop(); return; }
            if (DateTime.Now >= end.Value || Mode == "") { Mode = ""; return; } // (the setter clears the end and stops the timer)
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
            return (ok ? "PASS" : "FAIL") + " focus timer check: 1 hour, this evening (6 PM / 9 PM / none), next 8 AM";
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
        public static bool Allows(Note x) { return !WindowsQuiet() && Allows(Mode, x.App, Allowed); }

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
            if (mode == "dnd") return false;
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

        // The app in front is one of your games (its exe is in a Steam / Epic / Xbox library folder)
        static bool GameInFront()
        {
            int pid; Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
            string exe = Native.ProcessPath(pid);
            return GameLib.All.Any(g => InGameFolder(exe, g.Folder));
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
            var folders = GameLib.All.Select(g => g.Folder).Where(f => !string.IsNullOrEmpty(f)).ToArray();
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

        static void Menu(Dropdown d)
        {
            if (editing != null) { Edit(d); return; }
            d.Add(Dropdown.Header("Focus", null));
            string now = Mode;
            DateTime? until = Until;
            if (now != "" && until != null) d.Add(Dropdown.Info("On until " + When(until.Value)));
            foreach (string m in Modes)
            {
                string mode = m;
                d.Add(Dropdown.Row(Glyph(m), Name(m), null, m == now, () => { Mode = mode; d.Rebuild(); }));
            }
            // Timed: the mode that's on (Do Not Disturb when Focus is off), ending by itself
            d.Add(Dropdown.Section(Name(now == "" ? "dnd" : now)));
            DateTime clock = DateTime.Now;
            foreach (string c in new[] { "hour", "evening", "morning" })
            {
                string choice = c;
                DateTime? end = EndFor(c, clock);
                if (end == null) continue;
                string label = c == "hour" ? "For 1 hour" : c == "evening" ? "Until this evening" : clock.Hour < 8 ? "Until this morning" : "Until tomorrow morning";
                d.Add(Dropdown.Row(null, label, When(end.Value), false, () => { Mode = now == "" ? "dnd" : now; SetUntil(EndFor(choice, DateTime.Now)); d.Rebuild(); }));
            }
            d.Add(Dropdown.Line());
            foreach (string m in new[] { "work", "gaming", "sleep" })
            {
                string mode = m;
                d.Add(Dropdown.Row(null, Name(m) + " apps…", Allowed(m).Count + " allowed", false, () => { editing = mode; d.Rebuild(); }));
            }
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Info("Blocked notifications wait in Notification Center."));
        }

        static void Edit(Dropdown d)
        {
            string mode = editing;
            d.Add(Dropdown.Row("", Name(mode) + ": apps that can notify you", null, false, () => { editing = null; d.Rebuild(); }));
            List<string> allowed = Allowed(mode);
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
    }
}
