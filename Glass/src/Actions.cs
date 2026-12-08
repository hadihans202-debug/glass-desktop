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
            string result = Calc(q) ?? Convert(q);
            if (result == null) return null;
            return new Hit { Name = "= " + result, Detail = "Enter copies it", Glyph = "", Score = 1000, Run = () => System.Windows.Clipboard.SetText(result) };
        }

        // Plain arithmetic only (+ - * / % and brackets); x and ÷ work too
        public static string Calc(string q)
        {
            string e = q.Replace("×", "*").Replace("x", "*").Replace("X", "*").Replace("÷", "/").Replace(",", "").Trim();
            if (!Regex.IsMatch(e, @"^[\d\s\.\+\-\*\/\(\)%]+$") || !Regex.IsMatch(e, @"\d\s*[\+\-\*\/%]\s*[\d\(]")) return null;
            if (Regex.IsMatch(e, @"^\d+(-\d+){2,}$")) return null; // a date (2024-05-12) or a number with dashes, not a sum
            try
            {
                object v = new System.Data.DataTable().Compute(e, null);
                double d = System.Convert.ToDouble(v, CultureInfo.InvariantCulture);
                if (double.IsNaN(d) || double.IsInfinity(d)) return null;
                return Math.Round(d, 10).ToString("#,0.##########", CultureInfo.CurrentCulture);
            }
            catch { return null; }
        }

        // Each unit in its base unit (m, kg, l, m/s, bytes); temperatures are handled on their own
        static readonly Dictionary<string, Tuple<string, double>> Units = new Dictionary<string, Tuple<string, double>>(StringComparer.OrdinalIgnoreCase);
        static Actions()
        {
            Action<string, double, string> add = (kind, k, names) => { foreach (string n in names.Split(' ')) Units[n] = Tuple.Create(kind, k); };
            add("len", 1, "m meter meters metre metres");
            add("len", 1000, "km kilometer kilometers kilometre kilometres");
            add("len", 0.01, "cm centimeter centimeters");
            add("len", 0.001, "mm millimeter millimeters");
            add("len", 1609.344, "mi mile miles");
            add("len", 0.3048, "ft foot feet");
            add("len", 0.0254, "in inch inches");
            add("len", 0.9144, "yd yard yards");
            add("mass", 1, "kg kgs kilo kilos kilogram kilograms");
            add("mass", 0.001, "g gram grams");
            add("mass", 0.45359237, "lb lbs pound pounds");
            add("mass", 0.028349523125, "oz ounce ounces");
            add("mass", 6.35029318, "st stone stones");
            add("vol", 1, "l liter liters litre litres");
            add("vol", 0.001, "ml milliliter milliliters");
            add("vol", 3.785411784, "gal gallon gallons");
            add("vol", 0.2365882365, "cup cups");
            add("speed", 1 / 3.6, "kmh km/h kph");
            add("speed", 0.44704, "mph");
            add("speed", 1, "m/s");
            add("data", 1, "b byte bytes");
            add("data", 1024, "kb");
            add("data", 1024 * 1024, "mb");
            add("data", 1024.0 * 1024 * 1024, "gb");
            add("data", 1024.0 * 1024 * 1024 * 1024, "tb");
        }

        public static string Convert(string q)
        {
            Match m = Regex.Match(q.Trim().ToLowerInvariant(), @"^(-?[\d.,]+)\s*([a-z°/]+)\s+(?:to|in)\s+([a-z°/]+)$");
            double v;
            if (!m.Success || !double.TryParse(m.Groups[1].Value.Replace(",", ""), NumberStyles.Float, CultureInfo.InvariantCulture, out v)) return null;
            string a = m.Groups[2].Value.Replace("°", ""), b = m.Groups[3].Value.Replace("°", "");
            double r;
            string ta = Temp(a), tb = Temp(b);
            if (ta != null && tb != null)
            {
                double c = ta == "c" ? v : ta == "f" ? (v - 32) * 5 / 9 : v - 273.15;
                r = tb == "c" ? c : tb == "f" ? c * 9 / 5 + 32 : c + 273.15;
                return Math.Round(r, 2).ToString("#,0.##", CultureInfo.CurrentCulture) + " °" + tb.ToUpperInvariant();
            }
            Tuple<string, double> ua, ub;
            if (!Units.TryGetValue(a, out ua) || !Units.TryGetValue(b, out ub) || ua.Item1 != ub.Item1) return null;
            r = v * ua.Item2 / ub.Item2;
            return Math.Round(r, r < 1 ? 6 : 2).ToString("#,0.######", CultureInfo.CurrentCulture) + " " + b;
        }

        static string Temp(string u)
        {
            if (u == "c" || u == "celsius") return "c";
            if (u == "f" || u == "fahrenheit") return "f";
            if (u == "k" || u == "kelvin") return "k";
            return null;
        }

        // --shot self-check for the answer row
        public static string Check()
        {
            bool ok = Calc("12*7+3") == 87.ToString("#,0", CultureInfo.CurrentCulture) && Calc("(1+2)/4") == 0.75.ToString(CultureInfo.CurrentCulture)
                && Calc("chrome") == null && Calc("2024") == null && Calc("2024-05-12") == null && Calc("10-3") == 7.ToString(CultureInfo.CurrentCulture)
                && Convert("5 km to mi") == 3.11.ToString(CultureInfo.CurrentCulture) + " mi" && Convert("212 f to c") == "100 °C"
                && Convert("1 gb in mb") == 1024.ToString("#,0", CultureInfo.CurrentCulture) + " mb" && Convert("5 kg to km") == null;
            return (ok ? "PASS" : "FAIL") + " Spotlight math/units check";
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
            foreach (Game g in GameLib.All)
            {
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
