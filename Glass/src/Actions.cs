// Spotlight actions: math ("12*7+3"), unit conversion ("5 km to mi", "70 f to c"), clipboard history ("clip"),
// quick commands (Lock, Sleep, Empty Trash, Restart, Shut Down, Mission Control, Games), Settings pages and games.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows;
using Windows.ApplicationModel.DataTransfer;

namespace Glass
{
    public static partial class Actions // (online answers, web and URL rows: SpotlightPlus.cs)
    {
        // ---------------------------------------------------------- the answer row (math, units)

        public static Hit Answer(string q)
        {
            TimeSpan? timer = Countdown.Parse(q);
            if (timer != null) return new Hit { Name = "Start a " + Countdown.Text(timer.Value) + " timer", Detail = "Counts down in the menu bar", Glyph = "", Score = 1000, Run = () => Countdown.Start(timer.Value) };
            Hit live = LiveHit(q); // stopwatch, follow / unfollow a team (LiveSources2.cs)
            if (live != null) return live;
            return null; // (maths, units, currency and the time in a city are Answers.cs)
        }

        // --shot self-check for the answer row
        public static string Check()
        {
            bool ok = Answer("chrome") == null && Answer("12*7+3") == null && Answer("5 km to mi") == null; // (what Answers.cs answers is not answered twice)
            return (ok ? "PASS" : "FAIL") + " Spotlight answer row check";
        }

        // ---------------------------------------------------------- commands, Settings pages, games

        static readonly string[][] Commands =
        {
            new[] { "Lock Screen", "" }, new[] { "Sleep", "" }, new[] { "Empty Trash", "" },
            new[] { "Restart", "" }, new[] { "Shut Down", "" }, new[] { "Live Text", "" }, new[] { "Mission Control", "" }, new[] { "Games", "" },
        };

        static Action Command(string name)
        {
            switch (name)
            {
                case "Lock Screen": return () => Native.LockWorkStation();
                case "Sleep": return LogoMenu.Sleep;
                case "Empty Trash": return () => Native.SHEmptyRecycleBin(IntPtr.Zero, null, 0); // Windows asks to confirm
                case "Restart": return () => LogoMenu.Confirm("Restart now", "/r /t 0");
                case "Shut Down": return () => LogoMenu.Confirm("Shut down now", "/s /t 0");
                case "Mission Control": return MissionControl.Toggle;
                case "Live Text": return () => // (after Spotlight's fade: the screen copy must not have Spotlight on it)
                {
                    var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
                    t.Tick += (s, e) => { t.Stop(); LiveText.Start(); };
                    t.Start();
                };
                default: return GamesWindow.Toggle;
            }
        }

        static readonly string[,] Pages =
        {
            { "Wi-Fi", "network-wifi" }, { "Bluetooth & devices", "bluetooth" }, { "Display", "display" }, { "Night light", "nightlight" },
            { "Sound", "sound" }, { "Notifications", "notifications" }, { "Focus", "focus" }, { "Power & battery", "batterysaver" },
            { "Storage", "storagesense" }, { "Clipboard", "clipboard" }, { "Personalization", "personalization" }, { "Background", "personalization-background" },
            { "Colors", "colors" }, { "Themes", "themes" }, { "Lock screen", "lockscreen" }, { "Apps & features", "appsfeatures" },
            { "Default apps", "defaultapps" }, { "Startup apps", "startupapps" }, { "Accounts", "yourinfo" }, { "Sign-in options", "signinoptions" },
            { "Date & time", "dateandtime" }, { "Language & region", "regionlanguage" }, { "Gaming", "gaming-gamebar" }, { "Game Mode", "gaming-gamemode" },
            { "Accessibility", "easeofaccess" }, { "Privacy & security", "privacy" }, { "Windows Update", "windowsupdate" }, { "Mouse", "mousetouchpad" },
            { "Touchpad", "devices-touchpad" }, { "Keyboard", "keyboard" }, { "Printers & scanners", "printers" }, { "VPN", "network-vpn" },
            { "Mobile hotspot", "network-mobilehotspot" }, { "About this PC", "about" }, { "Graphics", "display-advancedgraphics" }, { "Network & internet", "network" },
        };

        // Commands, Settings pages and games whose name fits the query, scored like apps
        public static List<Hit> Matches(string q)
        {
            var list = new List<Hit>();
            foreach (string[] c in Commands)
            {
                int s = Search.ScoreName(c[0], q);
                if (s > 0) list.Add(new Hit { Name = c[0], Detail = "Command", Glyph = c[1], Score = s, Run = Command(c[0]) });
            }
            for (int i = 0; i < Pages.GetLength(0); i++)
            {
                int s = Search.ScoreName(Pages[i, 0], q);
                string uri = "ms-settings:" + Pages[i, 1];
                if (s > 0) list.Add(new Hit { Name = Pages[i, 0], Detail = "Settings", Glyph = "", Score = s - 5, Run = () => Catalog.Open(uri) });
            }
            HashSet<string> hiddenGames = GameLib.Keys("games_hidden");
            foreach (Game g in GameLib.All)
            {
                if (hiddenGames.Contains(g.Key)) continue; // (hidden from Games: hidden from Spotlight too)
                int s = Search.ScoreName(g.Name, q);
                Game game = g;
                if (s > 0) list.Add(new Hit { Name = g.Name, Detail = "Game", Icon = g.Cover ?? g.Icon, Glyph = "", Score = s + 5, Run = () => GameLib.Play(game, false) });
            }
            return list;
        }

        // ---------------------------------------------------------- clipboard history ("clip")

        public static bool WantsClipboard(string q) { return Regex.IsMatch(q.Trim(), @"^(clip|clipboard|paste)\b", RegexOptions.IgnoreCase); }

        // Windows' own clipboard history (Win+V), newest first; picking one puts it back on the clipboard
        // filter: only items containing it (what you typed after "clip"); picking one also pastes it
        public static void ClipHistory(string filter, Action<List<Hit>> done)
        {
            WinRt.Then(global::Windows.ApplicationModel.DataTransfer.Clipboard.GetHistoryItemsAsync(), r =>
            {
                if (r.Status != ClipboardHistoryItemsResultStatus.Success)
                {
                    done(new List<Hit> { new Hit { Name = "Turn on clipboard history", Detail = "Settings", Glyph = "", Run = () => Catalog.Open("ms-settings:clipboard") } });
                    return;
                }
                var items = r.Items.Where(i => i.Content.Contains(StandardDataFormats.Text)).Take(filter.Length > 0 ? 40 : 8).ToList();
                var hits = new Hit[items.Count];
                int left = items.Count;
                if (left == 0) { done(new List<Hit>()); return; }
                bool given = false;
                Action give = () => { if (given) return; given = true; done(hits.Where(h => h != null && h.Name.Length > 0).Take(8).ToList()); };
                // An item that never answers mustn't hold the list back: after 1.5 s, show what's there
                var late = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1500) };
                late.Tick += (s, e) => { late.Stop(); give(); };
                late.Start();
                for (int n = 0; n < items.Count; n++)
                {
                    int at = n;
                    ClipboardHistoryItem item = items[n];
                    WinRt.Then(item.Content.GetTextAsync(), text =>
                    {
                        string one = Regex.Replace(text ?? "", @"\s+", " ").Trim();
                        if (filter.Length == 0 || one.IndexOf(filter, StringComparison.CurrentCultureIgnoreCase) >= 0)
                            hits[at] = new Hit { Name = one.Length > 70 ? one.Substring(0, 69) + "…" : one, Detail = "Clipboard · Enter pastes", Glyph = "", Run = () =>
                            {
                                global::Windows.ApplicationModel.DataTransfer.Clipboard.SetHistoryItemAsContent(item);
                                var paste = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) }; // (once Spotlight has gone and your app is in front again)
                                paste.Tick += (s2, e2) => { paste.Stop(); MenuBar.Keys(0x11, 0x56); }; // Ctrl+V
                                paste.Start();
                            } };
                        if (--left == 0) { late.Stop(); give(); }
                    });
                }
            });
        }
    }
}
