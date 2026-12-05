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
            set { Notify.Dnd = value == "dnd"; Settings.Set("focus", value == "dnd" ? "" : value); }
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
        public static bool Allows(Note x) { return Allows(Mode, x.App, Allowed); }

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
            return (ok && bars && fullscreen ? "PASS" : "FAIL") + " focus filter check (and share-bar titles)";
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
        static IntPtr shellFor;
        static readonly int own = System.Diagnostics.Process.GetCurrentProcess().Id;
        public static bool Fullscreen()
        {
            int pid;
            IntPtr fg = Native.GetForegroundWindow();
            Native.GetWindowThreadProcessId(fg, out pid);
            if (pid == own) return false; // (Glass's own Apps grid / Mission Control aren't a game)
            if (Native.FullscreenInFront()) return true; // (cheap: checked every time, so F11 / Alt+Enter count at once)
            if (fg != shellFor || (DateTime.UtcNow - shellAt).TotalMilliseconds >= 250) // (Windows' state costs ~0.2 ms and the dock asks many times a second; a new front window asks again)
            {
                int state;
                shellFull = Native.SHQueryUserNotificationState(out state) == 0 && ShellFullscreen(state);
                shellAt = DateTime.UtcNow;
                shellFor = fg;
            }
            return shellFull;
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
            return GameInFront();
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
            foreach (string m in Modes)
            {
                string mode = m;
                d.Add(Dropdown.Row(Glyph(m), Name(m), null, m == now, () => { Mode = mode; d.Rebuild(); }));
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
