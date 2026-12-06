// Games (dock button): installed Steam (every Steam library), Epic and Xbox games with their covers, recently
// played first, Steam play time. Play starts it; "Gaming" first asks ModePicker for Gaming mode (only on that
// click), waits until G-Helper has switched, then starts it. Games also show in Spotlight.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Glass
{
    public class Game
    {
        public string Key, Name, Cover, Icon, Launch; // Cover: a portrait picture file; Icon: something Icons.Get can draw
        public string Folder;                         // where it's installed (banners pause while anything from here is in front)
        public int Minutes;
        public DateTime Last;
    }

    public static class GameLib
    {
        public static List<Game> All = new List<Game>(); // last scan
        // Steam tools that aren't games
        static readonly HashSet<string> NotGames = new HashSet<string> { "228980", "431960", "1070560", "1391110", "1628350", "250820", "1493710" };

        public static List<Game> Scan()
        {
            var list = new List<Game>();
            try { list.AddRange(Steam()); } catch (Exception e) { Log.Write(e); }
            try { list.AddRange(Epic()); } catch (Exception e) { Log.Write(e); }
            try { list.AddRange(Xbox()); } catch (Exception e) { Log.Write(e); }
            Dictionary<string, long> mine = Played();
            foreach (Game g in list)
            {
                long t;
                if (mine.TryGetValue(g.Key, out t)) { DateTime d = DateTimeOffset.FromUnixTimeSeconds(t).LocalDateTime; if (d > g.Last) g.Last = d; }
            }
            list = list.OrderByDescending(g => g.Last).ThenBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
            All = list;
            return list;
        }

        static IEnumerable<Game> Steam()
        {
            string root = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath", null) as string;
            if (root == null) yield break;
            root = Path.GetFullPath(root);
            var libs = new List<string> { root };
            string folders = Path.Combine(root, @"steamapps\libraryfolders.vdf");
            if (File.Exists(folders))
                foreach (Match m in Regex.Matches(File.ReadAllText(folders), "\"path\"\\s+\"(.+?)\""))
                {
                    string p = m.Groups[1].Value.Replace(@"\\", @"\");
                    if (!libs.Any(l => string.Equals(l.TrimEnd('\\'), p.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))) libs.Add(p);
                }
            Dictionary<string, Tuple<long, int>> stats = SteamStats(root);
            foreach (string lib in libs)
            {
                string apps = Path.Combine(lib, "steamapps");
                if (!Directory.Exists(apps)) continue;
                foreach (string acf in FilesOrNone(apps, "appmanifest_*.acf"))
                {
                    string text = ReadOrNull(acf);
                    if (text == null) continue;
                    string id = Field(text, "appid"), name = Field(text, "name"), flags = Field(text, "StateFlags"), dir = Field(text, "installdir");
                    int f;
                    if (id == null || name == null || NotGames.Contains(id) || !int.TryParse(flags, out f) || (f & 4) == 0) continue; // 4 = installed
                    var g = new Game { Key = "steam:" + id, Name = name, Launch = "steam://rungameid/" + id, Cover = SteamCover(root, id), Folder = dir != null ? Path.Combine(apps, "common", dir) : null };
                    Tuple<long, int> st;
                    if (stats.TryGetValue(id, out st)) { g.Last = DateTimeOffset.FromUnixTimeSeconds(st.Item1).LocalDateTime; g.Minutes = st.Item2; }
                    yield return g;
                }
            }
        }

        static string Field(string vdf, string key)
        {
            Match m = Regex.Match(vdf, "\"" + key + "\"\\s+\"(.*?)\"");
            return m.Success ? m.Groups[1].Value : null;
        }

        // The tall library picture from Steam's own cache (newer Steam keeps it in a hashed subfolder)
        // One file that can't be read (Steam rewrites its manifests at sign-in, just when Glass scans) skips that game,
        // not every game after it: the list is what keeps popups away from windowed games
        static string ReadOrNull(string path)
        {
            try { return File.ReadAllText(path); }
            catch (Exception e) { Log.Write("game scan: " + e.GetType().Name); return null; }
        }

        static string[] FilesOrNone(string dir, string pattern)
        {
            try { return Directory.GetFiles(dir, pattern); }
            catch (Exception e) { Log.Write("game scan: " + e.GetType().Name); return new string[0]; }
        }

        static string SteamCover(string root, string id)
        {
            try { return FindSteamCover(root, id); }
            catch (Exception e) { Log.Write("game cover: " + e.GetType().Name); return null; } // (a cover folder that can't be listed: no cover)
        }

        static string FindSteamCover(string root, string id)
        {
            string dir = Path.Combine(root, @"appcache\librarycache", id);
            foreach (string name in new[] { "library_600x900.jpg", "library_capsule.jpg" })
            {
                if (Directory.Exists(dir))
                {
                    string hit = Directory.EnumerateFiles(dir, name, SearchOption.AllDirectories).FirstOrDefault();
                    if (hit != null) return hit;
                }
                string flat = Path.Combine(root, @"appcache\librarycache", id + "_" + name);
                if (File.Exists(flat)) return flat;
            }
            return null;
        }

        // Last played (unix time) and minutes played per app id, from the signed-in Steam account's local config
        static Dictionary<string, Tuple<long, int>> SteamStats(string root)
        {
            var stats = new Dictionary<string, Tuple<long, int>>();
            string users = Path.Combine(root, "userdata");
            if (!Directory.Exists(users)) return stats;
            string config = Directory.GetDirectories(users).Select(u => Path.Combine(u, @"config\localconfig.vdf")).Where(File.Exists)
                .OrderByDescending(File.GetLastWriteTime).FirstOrDefault();
            if (config == null) return stats;
            string current = null;
            long last = 0; int minutes = 0;
            foreach (string raw in File.ReadLines(config))
            {
                string line = raw.Trim();
                Match key = Regex.Match(line, "^\"(\\d+)\"$");
                if (key.Success) { current = key.Groups[1].Value; last = 0; minutes = 0; continue; }
                if (current == null) continue;
                Match v = Regex.Match(line, "^\"(LastPlayed|Playtime)\"\\s+\"(\\d+)\"");
                if (!v.Success) continue;
                if (v.Groups[1].Value == "LastPlayed") long.TryParse(v.Groups[2].Value, out last); else int.TryParse(v.Groups[2].Value, out minutes);
                stats[current] = Tuple.Create(last, minutes);
            }
            return stats;
        }

        static IEnumerable<Game> Epic()
        {
            string dir = @"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
            if (!Directory.Exists(dir)) yield break;
            var json = new System.Web.Script.Serialization.JavaScriptSerializer();
            foreach (string file in Directory.GetFiles(dir, "*.item"))
            {
                Dictionary<string, object> m;
                try { m = json.Deserialize<Dictionary<string, object>>(File.ReadAllText(file)); } catch { continue; }
                Func<string, string> s = k => m.ContainsKey(k) && m[k] != null ? m[k].ToString() : "";
                var cats = m.ContainsKey("AppCategories") ? ((System.Collections.ArrayList)m["AppCategories"]).Cast<object>().Select(o => o.ToString()).ToList() : new List<string>();
                if (!cats.Contains("games") || s("LaunchExecutable") == "" || s("bIsIncompleteInstall") == "True") continue;
                string exe = Path.Combine(s("InstallLocation"), s("LaunchExecutable")).Replace('/', Path.DirectorySeparatorChar); // Epic writes forward slashes, which the icon reader rejects
                yield return new Game
                {
                    Key = "epic:" + s("AppName"), Name = s("DisplayName").Replace("®", "").Replace("™", "").Trim(), Icon = exe, Folder = s("InstallLocation").Replace('/', Path.DirectorySeparatorChar),
                    Launch = "com.epicgames.launcher://apps/" + s("CatalogNamespace") + "%3A" + s("CatalogItemId") + "%3A" + s("AppName") + "?action=launch&silent=true"
                };
            }
        }

        // Xbox app games: <drive>\XboxGames\<game>\Content\MicrosoftGame.config names the package; its Start entry launches it
        static IEnumerable<Game> Xbox()
        {
            foreach (DriveInfo d in DriveInfo.GetDrives().Where(x => x.DriveType == DriveType.Fixed && x.IsReady))
            {
                string root = Path.Combine(d.RootDirectory.FullName, "XboxGames");
                if (!Directory.Exists(root)) continue;
                foreach (string game in Directory.GetDirectories(root))
                {
                    string config = Path.Combine(game, @"Content\MicrosoftGame.config"), text = File.Exists(config) ? ReadOrNull(config) : null;
                    if (text == null) continue;
                    Match id = Regex.Match(text, "<Identity[^>]*Name=\"([^\"]+)\"");
                    if (!id.Success) continue;
                    AppEntry a = Catalog.Apps.FirstOrDefault(x => x.Aumid != null && x.Aumid.StartsWith(id.Groups[1].Value + "_", StringComparison.OrdinalIgnoreCase));
                    if (a != null) yield return new Game { Key = "xbox:" + a.Id, Name = a.Name, Icon = a.Parsing, Launch = "shell:AppsFolder\\" + a.Id, Folder = game };
                }
            }
        }

        // When each game was last started from Glass (Epic and Xbox keep no play history we can read)
        static Dictionary<string, long> Played()
        {
            var d = new Dictionary<string, long>();
            foreach (string part in Settings.Get("games_last", "").Split('|'))
            {
                int i = part.LastIndexOf('*'); long t;
                if (i > 0 && long.TryParse(part.Substring(i + 1), out t)) d[part.Substring(0, i)] = t;
            }
            return d;
        }

        static bool gamingPending;

        public static void Play(Game g, bool gaming)
        {
            if (!gaming || Charge.GamingReady()) { Launch(g); return; }
            if (gamingPending) return;
            try
            {
                using (var ask = EventWaitHandle.OpenExisting(@"Local\ModePickerGaming", System.Security.AccessControl.EventWaitHandleRights.Modify))
                    if (!ask.Set()) throw new InvalidOperationException("ModePicker did not receive the request.");
            }
            catch (Exception e) { GamingFailed(e.Message); return; }

            gamingPending = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                for (int i = 0; i < 32 && !Charge.GamingReady(); i++) Thread.Sleep(250);
                bool ready = Charge.GamingReady();
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    gamingPending = false;
                    if (ready) Launch(g);
                    else GamingFailed("G-Helper did not confirm the Gaming power mode and Standard GPU mode.");
                }));
            });
        }

        static void GamingFailed(string detail)
        {
            Log.Write("gaming mode: " + detail);
            Banner.Pop(new Note { App = "Games", Title = "Couldn't switch to Gaming mode", Body = "Use Play to start with your current settings.", When = DateTime.Now });
        }

        static void Launch(Game g)
        {
            Dictionary<string, long> d = Played();
            d[g.Key] = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            Settings.Set("games_last", string.Join("|", d.OrderByDescending(k => k.Value).Take(40).Select(k => k.Key.Replace("|", "") + "*" + k.Value)));
            Catalog.Open(g.Launch);
        }

        public static string Hours(int minutes)
        {
            if (minutes <= 0) return null;
            return minutes < 60 ? minutes + " min played" : (minutes / 60) + " h played";
        }
    }

    // ---------------------------------------------------------------- the Games window

    public class GamesWindow : GlassWindow
    {
        static GamesWindow current;
        readonly WrapPanel grid = new WrapPanel();
        readonly TextBlock count;
        bool hiding;
        const double CoverW = 150, CoverH = 225;

        public static void Toggle()
        {
            if (current == null) current = new GamesWindow();
            if (current.IsVisible && !current.hiding) { current.HideAnimated(); return; }
            current.Open();
        }

        GamesWindow()
        {
            Topmost = true;
            Radius = 24;
            Milk = -0.4; // darker than the Apps grid: covers and names stay readable over busy windows
            Soften = 12;
            double w = Math.Min(1060, SystemParameters.PrimaryScreenWidth - 120), h = Math.Min(700, SystemParameters.PrimaryScreenHeight - 180);
            GlassWidth = w;
            Height = h + 2 * Shadow;
            Root.Height = h;
            var col = new DockPanel { Margin = new Thickness(28, 20, 16, 16) };
            var head = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 14) };
            head.Children.Add(new TextBlock { Text = "Games", FontFamily = Theme.Display, FontSize = 26, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary });
            count = new TextBlock { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(12, 0, 0, 5) };
            head.Children.Add(count);
            DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);
            col.Children.Add(head);
            col.Children.Add(Theme.Rubber(new ScrollViewer { Content = grid, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly }));
            Root.Children.Add(col);
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { HideAnimated(); e.Handled = true; } };
            Deactivated += (s, e) => HideAnimated();
        }

        void Open()
        {
            hiding = false;
            Left = (SystemParameters.PrimaryScreenWidth - Width) / 2;
            Top = (SystemParameters.PrimaryScreenHeight - Height) / 2;
            Build(GameLib.All); // what was found last time, at once; a fresh scan follows
            Show();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(Handle);
            Activate();
            SpringIn(0.95);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<Game> fresh = GameLib.Scan();
                Dispatcher.BeginInvoke(new Action(() => { if (IsVisible) Build(fresh); }));
            });
        }

        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            hiding = true;
            SpringOut(0.97, () => { Hide(); hiding = false; grid.Children.Clear(); Native.TrimMemory(); }); // covers dropped: memory back
        }

        // --shot: open with the library scanned right now
        public static void OpenForShot() { GameLib.Scan(); Toggle(); }

        string built; // the games shown, so the fresh scan only rebuilds when something changed

        void Build(List<Game> games)
        {
            string keys = string.Join("|", games.Select(x => x.Key + x.Minutes));
            if (keys == built && grid.Children.Count > 0) return;
            built = keys;
            grid.Children.Clear();
            count.Text = games.Count == 0 ? "No installed games found" : games.Count + (games.Count == 1 ? " game" : " games");
            foreach (Game g in games) grid.Children.Add(Card(g));
        }

        FrameworkElement Card(Game g)
        {
            var art = new Grid { Width = CoverW, Height = CoverH, ClipToBounds = true };
            art.Clip = new RectangleGeometry(new Rect(0, 0, CoverW, CoverH), 10, 10);
            if (g.Cover != null && File.Exists(g.Cover))
            {
                // Decoded just after the window shows (like the Apps grid's icons), so opening never stalls
                var img = new Image { Stretch = Stretch.UniformToFill };
                art.Children.Add(img);
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => img.Source = Load(g.Cover)));
            }
            else
            {
                // No cover on this PC (Epic, Xbox): the game's own icon on a dark tile
                art.Children.Add(new Border { Background = new LinearGradientBrush(Color.FromRgb(70, 72, 86), Color.FromRgb(34, 35, 44), 90) });
                art.Children.Add(new Image { Source = Icons.Get(g.Icon, 192), Width = 84, Height = 84 });
                art.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(10, 0, 10, 16) });
            }
            // On hover: Play and Gaming buttons over the bottom of the cover
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 10), Opacity = 0 };
            buttons.Children.Add(Button("\uE768", "Play", "Play", () => { HideAnimated(); GameLib.Play(g, false); }));
            buttons.Children.Add(Button("\uE7FC", "Gaming", "Switch to Gaming mode, then play", () => { HideAnimated(); GameLib.Play(g, true); }));
            var shade = new Border { Height = 70, VerticalAlignment = VerticalAlignment.Bottom, Opacity = 0, Background = new LinearGradientBrush(Color.FromArgb(0, 0, 0, 0), Color.FromArgb(170, 0, 0, 0), 90) };
            art.Children.Add(shade);
            art.Children.Add(buttons);
            var card = new StackPanel { Width = CoverW, Margin = new Thickness(0, 0, 18, 18), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            card.Children.Add(art);
            card.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(2, 7, 2, 0) });
            string hours = GameLib.Hours(g.Minutes);
            if (hours != null) card.Children.Add(new TextBlock { Text = hours, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, Margin = new Thickness(2, 1, 2, 0) });
            card.MouseEnter += (s, e) => { Fade(buttons, 1, 140); Fade(shade, 1, 140); };
            card.MouseLeave += (s, e) => { Fade(buttons, 0, 200); Fade(shade, 0, 200); };
            art.MouseLeftButtonUp += (s, e) => { HideAnimated(); GameLib.Play(g, false); }; // the cover itself = Play
            return card;
        }

        static FrameworkElement Button(string glyph, string text, string tip, Action run)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(Dropdown.Glyph(glyph, 11, Brushes.Black));
            row.Children.Add(new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Brushes.Black, Margin = new Thickness(5, 0, 0, 1) });
            var b = new Border { CornerRadius = new CornerRadius(13), Padding = new Thickness(10, 4, 11, 4), Margin = new Thickness(3, 0, 3, 0), Background = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255)), Child = row, ToolTip = tip };
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; run(); };
            return b;
        }

        static ImageSource Load(string path)
        {
            if (path == null || !File.Exists(path)) return null;
            try
            {
                var b = new BitmapImage();
                b.BeginInit();
                b.UriSource = new Uri(path);
                b.DecodePixelWidth = 300; // 2x the card, not the full picture
                b.CacheOption = BitmapCacheOption.OnLoad;
                b.EndInit();
                b.Freeze();
                return b;
            }
            catch { return null; }
        }
    }
}
