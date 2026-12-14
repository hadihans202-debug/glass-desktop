// Games (dock button): installed Steam (every Steam library), Epic and Xbox games with their covers, plus games added
// by hand (a program, shortcut or link, a name, optional cover). Play starts it; "Gaming" first asks ModePicker for
// Gaming mode (only on that click), waits until G-Helper has switched, then starts it. Games also show in Spotlight.
// Header: close (red dot), Add game, Options (sort, show hidden, rescan). Right-click a game: favourite, launch options,
// edit, show in folder, hide (stores' and found games) or remove (added ones). Loose games (a developer's build, a zip,
// itch.io) are found by folder: Downloads, Desktop, Documents\Games, <drive>\Games, itch's apps folder and any folder added
// in Options. Everything chosen is kept in glass-settings.txt:
// games_manual, games_args, games_fav, games_hidden, games_showhidden, games_sort, games_folders, games_epic_roots, games_ignored.
// A game with no cover on this PC gets one from steamgriddb.com when the owner has entered a (free) API key in Options: only the
// game's name or Steam id goes out, the picture is kept in <Glass folder>\game-covers and never fetched twice.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Glass
{
    public class Game
    {
        public string Key, Name, Cover, Icon, Launch; // Cover: a portrait picture file; Icon: something Icons.Get can draw
        public string Folder;                         // where it's installed (banners pause while anything from here is in front)
        public int Minutes;      // total play time: Steam's own, or what Glass saw for the others
        public int WeekMinutes;  // played in the last 7 days, seen by Glass (games started from here)
        public DateTime Last;
        // Glass can tell when it's running (its program or folder is known): play time is counted and a plan can be applied and given back
        public bool Watchable { get { return Folder != null || ((IsManual || IsFound) && Launch != null && !Launch.Contains("://") && Launch.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)); } }
        public bool IsFound { get { return Key != null && Key.StartsWith("found:"); } }   // found in a folder: Launch is its program
        // Launch options reach Steam games and programs (.exe); a shortcut or link carries its own
        public bool TakesOptions { get { return Key != null && (Key.StartsWith("steam:") || ((IsManual || IsFound) && Launch != null && !Launch.Contains("://") && Launch.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))); } }
        public bool IsManual { get { return Key != null && Key.StartsWith("manual:"); } } // added by hand: Launch is its program / shortcut / link
    }

    public static class GameLib
    {
        public static List<Game> All = new List<Game>(); // last scan
        // Steam tools that aren't games
        static readonly HashSet<string> NotGames = new HashSet<string> { "228980", "431960", "1070560", "1391110", "1628350", "250820", "1493710" };

        static readonly object scanLock = new object();

        // One scan at a time (they run on worker threads): a second waits, then reuses the folder results the first one cached
        public static List<Game> Scan(bool fresh = false) // fresh: look through the folders again (otherwise what the last look found, up to 10 minutes old)
        {
            List<Game> r;
            lock (scanLock) { r = ScanAll(fresh); }
            ResumeRestore();
            return r;
        }

        static List<Game> ScanAll(bool fresh)
        {
            var list = new List<Game>();
            // (logged by type only: messages hold paths, Steam's with the account id)
            try { list.AddRange(Steam()); } catch (Exception e) { Log.Write("game scan steam: " + e.GetType().Name); }
            try { list.AddRange(Epic()); } catch (Exception e) { Log.Write("game scan epic: " + e.GetType().Name); }
            try { list.AddRange(Xbox()); } catch (Exception e) { Log.Write("game scan xbox: " + e.GetType().Name); }
            try { list.AddRange(Manual()); } catch (Exception e) { Log.Write("game scan added: " + e.GetType().Name); }
            foreach (Game f in Found(fresh)) // (not the ones a store or the owner already lists)
                if (!list.Any(g => g.Launch == f.Launch || (g.Folder != null && f.Launch.StartsWith(g.Folder.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)))) list.Add(f);
            Dictionary<string, long> mine = Played();
            foreach (Game g in list)
            {
                long t;
                if (mine.TryGetValue(g.Key, out t)) { DateTime d = DateTimeOffset.FromUnixTimeSeconds(t).LocalDateTime; if (d > g.Last) g.Last = d; }
            }
            Dictionary<string, int> week, total;
            Tally(Settings.Get("games_sessions", ""), Settings.Get("games_total", ""), DateTimeOffset.UtcNow.AddDays(-7).ToUnixTimeSeconds(), out week, out total);
            foreach (Game g in list)
            {
                int m;
                g.WeekMinutes = week.TryGetValue(g.Key, out m) ? m : 0;
                if (!g.Key.StartsWith("steam:") && total.TryGetValue(g.Key, out m)) g.Minutes = m; // (Steam keeps its own total, with the time played outside Glass)
            }
            foreach (Game g in list)
            {
                if (g.Cover == ChoiceArt(g.Key, false)) g.Cover = null; // Found() can reuse an object after artwork reset.
                g.Cover = CustomArt(g.Key, false) ?? g.Cover ?? CachedCover(g.Key);
            } // (fetched earlier from SteamGridDB)
            // A hidden game (Steam's Blender, say) no longer counts as a game in front: no folder, so it holds no banners or hotkeys. A copy: the found list is cached
            HashSet<string> hidden = Keys("games_hidden");
            if (hidden.Count > 0)
                list = list.Select(g => !hidden.Contains(g.Key) || g.Folder == null ? g : new Game { Key = g.Key, Name = g.Name, Cover = g.Cover, Icon = g.Icon, Launch = g.Launch, Minutes = g.Minutes, WeekMinutes = g.WeekMinutes, Last = g.Last }).ToList();
            list = Sorted(list, "recent"); // (All is every game, hidden ones too, so Spotlight can skip them itself)
            All = list;
            return list;
        }

        static IEnumerable<Game> Steam()
        {
            string root = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath", null) as string;
            if (root == null) yield break;
            root = Path.GetFullPath(root);
            Dictionary<string, Tuple<long, int>> stats;
            try { stats = SteamStats(root); }
            catch (Exception e) { Log.Write("game scan: " + e.GetType().Name); stats = new Dictionary<string, Tuple<long, int>>(); } // (Steam rewrites it at sign-in: the games still count, without play times)
            foreach (string apps in Downloads.SteamLibraries()) // (the same library list and manifest reader as the Downloads card)
                foreach (string acf in FilesOrNone(apps, "appmanifest_*.acf"))
                {
                    string text = ReadOrNull(acf);
                    Downloads.Acf a = text != null ? Downloads.ParseAcf(text) : null;
                    if (a == null || a.Name == null || a.Id == null || NotGames.Contains(a.Id) || (a.Flags & 4) == 0) continue; // 4 = installed
                    var g = new Game { Key = "steam:" + a.Id, Name = a.Name, Launch = "steam://rungameid/" + a.Id, Cover = SteamCover(root, a.Id), Folder = a.Dir != null ? Path.Combine(apps, "common", a.Dir) : null };
                    Tuple<long, int> st;
                    if (stats.TryGetValue(a.Id, out st)) { g.Last = DateTimeOffset.FromUnixTimeSeconds(st.Item1).LocalDateTime; g.Minutes = st.Item2; }
                    yield return g;
                }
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

        // The old launcher kept a list of what's installed (the .item files). The new one keeps none we can read, but every Epic game
        // folder has .egstore\*.manifest, a binary manifest that names the game's app and program: that works with either launcher
        static List<Game> Epic()
        {
            var games = new List<Game>();
            try { games.AddRange(EpicList()); } catch (Exception e) { Log.Write("game scan epic list: " + e.GetType().Name); }
            var roots = new List<string>();
            foreach (DriveInfo d in DriveInfo.GetDrives().Where(x => x.DriveType == DriveType.Fixed && x.IsReady)) { roots.Add(Path.Combine(d.RootDirectory.FullName, @"Program Files\Epic Games")); roots.Add(Path.Combine(d.RootDirectory.FullName, "Epic Games")); }
            roots.AddRange(Settings.Get("games_epic_roots", "").Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries)); // (libraries seen before, on any drive)
            foreach (Game g in games) { string parent = g.Folder != null ? Path.GetDirectoryName(g.Folder.TrimEnd('\\')) : null; if (parent != null) roots.Add(parent); }
            var seen = new HashSet<string>(games.Select(g => g.Key)); // (a game in both lists shows once)
            var used = new List<string>();
            foreach (string root in roots.Distinct(StringComparer.OrdinalIgnoreCase))
            {
                string[] dirs;
                try { if (!Directory.Exists(root)) continue; dirs = Directory.GetDirectories(root); }
                catch (Exception) { continue; }
                bool any = false;
                foreach (string dir in dirs)
                {
                    Game g = null;
                    try { g = EpicFolder(dir); } catch (Exception e) { Log.Write("game scan epic folder: " + e.GetType().Name); }
                    if (g == null) continue;
                    any = true;
                    if (seen.Add(g.Key)) games.Add(g);
                }
                if (any) used.Add(root);
            }
            if (used.Count > 0) Settings.Set("games_epic_roots", string.Join("|", used)); // (no write when unchanged)
            return games;
        }

        // A game folder: its .egstore manifest with a program named (the others in there are add-on chunks), the app name from the .mancpn when there is one
        public static Game EpicFolder(string dir)
        {
            string store = Path.Combine(dir, ".egstore");
            if (!Directory.Exists(store)) return null;
            string[] meta = null;
            foreach (string file in Directory.GetFiles(store, "*.manifest"))
            {
                try { using (FileStream fs = File.OpenRead(file)) meta = EpicMeta(fs); }
                catch (Exception) { meta = null; } // (a manifest being rewritten by an update: skipped)
                if (meta != null && meta[2] != "") break;
            }
            if (meta == null || meta[2] == "") return null;
            string app = meta[0];
            foreach (string file in Directory.GetFiles(store, "*.mancpn"))
                try
                {
                    if (new FileInfo(file).Length > 65536) continue;
                    var m = new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<Dictionary<string, object>>(File.ReadAllText(file));
                    if (m.ContainsKey("AppName") && m["AppName"] is string && ((string)m["AppName"]).Length > 0) { app = (string)m["AppName"]; break; }
                }
                catch (Exception) { }
            app = Regex.Replace(app, "ReleaseBuilds$", ""); // (Fortnite's build is "FortniteReleaseBuilds"; the launcher's name for the game is "Fortnite")
            if (!Regex.IsMatch(app, @"^[\w.+\-]{1,100}$")) return null; // (it becomes a key and a link)
            string root = dir.TrimEnd('\\'), exe = Path.GetFullPath(Path.Combine(root, meta[2].Replace('/', '\\')));
            if (!exe.StartsWith(root + "\\", StringComparison.OrdinalIgnoreCase) || !File.Exists(exe)) return null; // (the program must be inside the game's folder)
            return new Game { Key = "epic:" + app, Name = Path.GetFileName(root).Replace("®", "").Replace("™", "").Trim(), Icon = exe, Folder = root, Launch = "com.epicgames.launcher://apps/" + Uri.EscapeDataString(app) + "?action=launch&silent=true" };
        }

        // Epic's binary manifest: header (magic 0x44BEC00C, header size, sizes, SHA1, stored-as flags), then the data, zlib-packed when the flag's low bit is set.
        // Its first section names the build: app, version, program, command line. Only that start is read (the whole file is tens of MB). The file is untrusted:
        // sizes are capped and anything odd gives null. {AppName, BuildVersion, LaunchExe, LaunchCommand}
        // Older installs have a JSON manifest instead (first byte "{"): AppNameString, BuildVersionString, LaunchExeString, LaunchCommand
        public static string[] EpicMeta(Stream s)
        {
            try
            {
                if (s.ReadByte() == '{') return EpicJson(s);
                s.Position = 0;
                var r = new BinaryReader(s);
                if (r.ReadUInt32() != 0x44BEC00C) return null;
                uint headerSize = r.ReadUInt32(), plain = r.ReadUInt32(), packed = r.ReadUInt32();
                if (headerSize < 37 || headerSize > 4096 || plain < 16 || plain > (512u << 20) || packed > (512u << 20)) return null;
                s.Seek(20, SeekOrigin.Current); // SHA1
                bool zipped = (r.ReadByte() & 1) != 0;
                s.Position = headerSize;
                Stream data = s;
                if (zipped) { if (s.ReadByte() < 0 || s.ReadByte() < 0) return null; data = new DeflateStream(s, CompressionMode.Decompress, true); } // (2 zlib header bytes, then plain deflate)
                var d = new byte[(int)Math.Min(plain, 4096)];
                int n = 0, k;
                while (n < d.Length && (k = data.Read(d, n, d.Length - n)) > 0) n += k;
                var m = new BinaryReader(new MemoryStream(d, 0, n));
                uint metaSize = m.ReadUInt32();
                if (metaSize < 16 || metaSize > (1u << 20)) return null;
                m.ReadByte(); m.ReadInt32(); m.ReadByte(); m.ReadInt32(); // data version, feature level, is-file-data, app id
                return new[] { FString(m), FString(m), FString(m), FString(m) };
            }
            catch (Exception) { return null; }
        }

        static string[] EpicJson(Stream s)
        {
            if (s.Length > (8 << 20)) return null; // (a JSON manifest lists every file: a few MB at most)
            s.Position = 0;
            var bytes = new byte[(int)s.Length];
            int n = 0, k;
            while (n < bytes.Length && (k = s.Read(bytes, n, bytes.Length - n)) > 0) n += k;
            var m = new System.Web.Script.Serialization.JavaScriptSerializer { MaxJsonLength = int.MaxValue }.Deserialize<Dictionary<string, object>>(System.Text.Encoding.UTF8.GetString(bytes, 0, n));
            string[] keys = { "AppNameString", "BuildVersionString", "LaunchExeString", "LaunchCommand" }, got = new string[4];
            for (int i = 0; i < 4; i++)
            {
                object v;
                if (!m.TryGetValue(keys[i], out v)) v = "";
                got[i] = v as string;
                if (got[i] == null || got[i].Length > 1024) return null; // (a number or a list there: not a manifest we know)
            }
            return got;
        }

        // Unreal's string: int32 length (counting the end 0), positive = 8-bit text, negative = UTF-16 with that many characters
        static string FString(BinaryReader r)
        {
            int len = r.ReadInt32();
            if (len < -1024 || len > 1024) throw new InvalidDataException();
            if (len == 0) return "";
            byte[] b = r.ReadBytes(len > 0 ? len : -len * 2);
            if (b.Length != (len > 0 ? len : -len * 2)) throw new EndOfStreamException();
            return len > 0 ? System.Text.Encoding.GetEncoding(28591).GetString(b, 0, len - 1) : System.Text.Encoding.Unicode.GetString(b, 0, -len * 2 - 2);
        }

        static IEnumerable<Game> EpicList()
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

        // ---- games added by hand, and the owner's choices (all in glass-settings.txt; "|" between entries, "," between fields, each field percent-encoded)
        static IEnumerable<Game> Manual()
        {
            foreach (string[] m in Decode(Settings.Get("games_manual", ""), 3)) // path, name, cover
            {
                string path = m[0], dir = null;
                bool url = IsUrl(path);
                if (!url && !File.Exists(path)) continue; // (a drive that isn't plugged in: the entry is kept, shown again when it is)
                if (!url && path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) { dir = Path.GetDirectoryName(path); if (dir == null || TooBroad(dir)) dir = null; } // (never Downloads, a drive, Windows...: every window in it would count as this game)
                yield return new Game { Key = KeyOf(path), Name = m[1], Cover = m[2] != "" ? m[2] : null, Icon = path, Launch = path, Folder = dir };
            }
        }

        // A folder too wide to be one game's: a drive, the user folder, Windows, or one of the folders searched for games (the game is a folder inside)
        public static bool TooBroad(string dir)
        {
            if (string.IsNullOrWhiteSpace(dir)) return true;
            string root;
            try { root = Path.GetPathRoot(dir); }
            catch (ArgumentException) { return true; }
            catch (NotSupportedException) { return true; }
            string d = dir.TrimEnd('\\'), win = Environment.GetFolderPath(Environment.SpecialFolder.Windows).TrimEnd('\\');
            return string.IsNullOrEmpty(root) || root == dir || d.Equals(win, StringComparison.OrdinalIgnoreCase) || d.StartsWith(win + "\\", StringComparison.OrdinalIgnoreCase)
                || d.Equals(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)
                || SearchFolders().Any(f => d.Equals(f.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase));
        }

        // ---- loose games: a developer's build, a zip, itch.io. No store to ask, so a folder counts as a game when it holds an engine's files and a program
        static List<Game> foundCache;
        static DateTime foundAt;
        static readonly string[] EngineFiles = { "UnityPlayer.dll", "GameAssembly.dll", "data.win", "FNA.dll", "love.dll", "steam_api.dll", "steam_api64.dll" }; // Unity, Unity IL2CPP, GameMaker, FNA, LOVE, Steamworks
        static readonly HashSet<string> SkipFolders = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { "steamapps", "Steam", "Epic Games", "XboxGames", "WindowsApps", "node_modules", "$RECYCLE.BIN", "System Volume Information", "Windows", "Program Files", "Program Files (x86)" };
        static readonly Regex NotTheGame = new Regex("unins|crash|handler|redist|setup|install|dxweb|updater|helper|bugreport|notification|^cef|python", RegexOptions.IgnoreCase);

        static string[] UserFolders() { return Settings.Get("games_folders", "").Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries); } // added in Options

        // FOLDERID_Downloads (it can be moved), as Downloads.cs asks for it
        static string DownloadsDir() { return Native.KnownFolder(new Guid("374DE290-123F-4565-9164-39C4925E467B")) ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads"); }

        static List<string> BuiltIn()
        {
            var l = new List<string>();
            l.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"itch\apps"));
            l.Add(DownloadsDir());
            l.Add(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory));
            l.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "Games"));
            foreach (DriveInfo d in DriveInfo.GetDrives().Where(x => x.DriveType == DriveType.Fixed && x.IsReady)) l.Add(Path.Combine(d.RootDirectory.FullName, "Games"));
            return l;
        }

        public static IEnumerable<string> SearchFolders() { return BuiltIn().Concat(UserFolders()).Distinct(StringComparer.OrdinalIgnoreCase); }

        static List<Game> Found(bool fresh)
        {
            if (!fresh && foundCache != null && DateTime.Now - foundAt < TimeSpan.FromMinutes(10)) return foundCache;
            var found = new List<Game>();
            string[] mine = UserFolders();
            List<string> builtIn = BuiltIn();
            foreach (string root in SearchFolders())
            {
                int[] budget = { 3000 }; // folders looked at per search folder: a huge Downloads can't stall the scan
                try
                {
                    if (!Directory.Exists(root)) continue;
                    // (a folder picked in Options may be the game's own; Downloads, Desktop and the like never are, nor is a whole drive)
                    if (mine.Contains(root, StringComparer.OrdinalIgnoreCase) && Path.GetPathRoot(root) != root && !builtIn.Contains(root, StringComparer.OrdinalIgnoreCase)) Walk(root, 2, found, budget);
                    else foreach (string sub in Directory.GetDirectories(root)) if (!SkipFolders.Contains(Path.GetFileName(sub))) Walk(sub, 2, found, budget);
                }
                catch (Exception e) { Log.Write("game scan folders: " + e.GetType().Name); }
            }
            foundCache = found;
            foundAt = DateTime.Now;
            return found;
        }

        // A game folder, or (down to 2 levels: a zip often unpacks into a folder in a folder) the game folders under it
        static void Walk(string dir, int depth, List<Game> into, int[] budget)
        {
            if (budget[0]-- <= 0) return;
            string[] subs;
            try
            {
                if (LooksLikeGame(dir)) { string exe = BestExe(dir); if (exe != null) { into.Add(Loose(exe, dir)); return; } }
                if (depth == 0) return;
                subs = Directory.GetDirectories(dir);
            }
            catch (Exception) { return; } // (a folder that can't be read: skipped)
            foreach (string s in subs) if (!SkipFolders.Contains(Path.GetFileName(s))) Walk(s, depth - 1, into, budget);
        }

        public static bool LooksLikeGame(string dir)
        {
            foreach (string f in EngineFiles) if (File.Exists(Path.Combine(dir, f))) return true;
            return Directory.Exists(Path.Combine(dir, "Engine")) || Directory.Exists(Path.Combine(dir, "renpy")) || Directory.GetFiles(dir, "*.pck").Length > 0 || Directory.GetFiles(dir, "MonoGame*.dll").Length > 0; // Unreal, Ren'Py, Godot, MonoGame
        }

        // The game's own program: the biggest one that isn't an installer, crash reporter or helper
        public static string BestExe(string dir)
        {
            return Directory.GetFiles(dir, "*.exe").Where(f => !NotTheGame.IsMatch(Path.GetFileName(f))).OrderByDescending(f => new FileInfo(f).Length).FirstOrDefault();
        }

        static Game Loose(string exe, string dir)
        {
            string name = null;
            try { name = FileVersionInfo.GetVersionInfo(exe).ProductName; } catch (Exception) { }
            if (string.IsNullOrWhiteSpace(name) || Regex.IsMatch(name, "unity|unreal|godot|game ?maker|love|ren.?py|monogame", RegexOptions.IgnoreCase)) name = Path.GetFileNameWithoutExtension(exe); // (an engine's name is no game's)
            return new Game { Key = "found:" + exe.Replace("|", "%7C"), Name = name.Replace('_', ' ').Trim(), Icon = exe, Launch = exe, Folder = dir };
        }

        public static bool IsUrl(string p) { return p != null && p.Contains("://"); }
        public static string KeyOf(string path) { return "manual:" + path.Replace("|", "%7C"); }

        public static string Encode(List<string[]> rows) { return string.Join("|", rows.Select(r => string.Join(",", r.Select(f => Uri.EscapeDataString(f ?? ""))))); }
        public static List<string[]> Decode(string text, int fields)
        {
            var rows = new List<string[]>();
            foreach (string part in text.Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries))
            {
                string[] f = part.Split(',');
                if (f.Length == fields) rows.Add(f.Select(x => Uri.UnescapeDataString(x)).ToArray());
            }
            return rows;
        }

        // ---- learning from play: a fullscreen game that is in no library (a launcher's own build, a free indie build) is offered once it has closed
        static readonly HashSet<string> asked = new HashSet<string>(StringComparer.OrdinalIgnoreCase); // (once per run of Glass)
        // shortcut: a fixed list of programs that go fullscreen but aren't games; the owner's "Never" covers the rest
        static readonly string[] NotAGame = { "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "iexplore", "vlc", "mpv", "potplayer", "potplayermini64", "wmplayer", "mpc-hc", "mpc-hc64", "explorer", "powerpnt", "mstsc", "obs64", "teams", "ms-teams", "zoom", "slack", "discord", "spotify", "code", "devenv", "notepad", "windowsterminal", "applicationframehost", "msedgewebview2", "claude", "sharex", "photos", "movies" };
        // Pure, for the self-check: worth asking about? (5 minutes or more, not known, not a browser or player, not in Windows, not refused before)
        public static bool Worth(string exe, TimeSpan played, bool known, HashSet<string> ignored)
        {
            if (string.IsNullOrEmpty(exe) || known || played < TimeSpan.FromMinutes(5) || Array.IndexOf(NotAGame, Path.GetFileNameWithoutExtension(exe).ToLowerInvariant()) >= 0) return false;
            string win = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            return !(win.Length > 0 && exe.StartsWith(win.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)) && !ignored.Contains(KeyOf(exe));
        }

        // From GameSession.End, on the UI thread. Asked a few seconds later (the desktop is back), and never over another game. Titles and paths are not logged
        public static void Offer(string exe, string name, TimeSpan played)
        {
            if (!Worth(exe, played, All.Any(x => !string.IsNullOrEmpty(x.Folder) && exe != null && exe.StartsWith(x.Folder.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)), Keys("games_ignored")) || !asked.Add(exe)) return;
            string shown = string.IsNullOrWhiteSpace(name) ? GuessName(exe) : name;
            int min = (int)played.TotalMinutes;
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
            t.Tick += (s, e) =>
            {
                t.Stop();
                if (Glass.Focus.GameHold() != null || !File.Exists(exe)) return;
                Log.Write("games: asking whether to add a game learned from play");
                new AddOffer(shown, min, pick =>
                {
                    if (pick == "add") { SaveManual(null, exe, shown, "", ""); ThreadPool.QueueUserWorkItem(_ => Scan(true)); }
                    else if (pick == "never") Flip("games_ignored", KeyOf(exe));
                }).Show();
            };
            t.Start();
        }

        public static void SaveManual(string oldPath, string path, string name, string cover, string args)
        {
            List<string[]> rows = Decode(Settings.Get("games_manual", ""), 3);
            rows.RemoveAll(r => r[0] == path || r[0] == oldPath);
            rows.Add(new[] { path, name, cover });
            Settings.Set("games_manual", Encode(rows));
            SetArgs(KeyOf(path), args);
            if (oldPath != null && oldPath != path) // (a new path is a new key: its favourite mark and last played time come along)
            {
                string from = KeyOf(oldPath), to = KeyOf(path);
                if (Keys("games_fav").Contains(from) && !Keys("games_fav").Contains(to)) Flip("games_fav", to);
                Dictionary<string, long> d = Played();
                long t;
                if (d.TryGetValue(from, out t)) { d[to] = t; SavePlayed(d); }
                Forget(oldPath);
            }
        }

        static void SavePlayed(Dictionary<string, long> d) { Settings.Set("games_last", string.Join("|", d.OrderByDescending(k => k.Value).Take(40).Select(k => k.Key.Replace("|", "") + "*" + k.Value))); }

        public static void RemoveManual(string path)
        {
            List<string[]> rows = Decode(Settings.Get("games_manual", ""), 3);
            rows.RemoveAll(r => r[0] == path);
            Settings.Set("games_manual", Encode(rows));
            Forget(path);
        }

        static void Forget(string path) // its launch options, favourite mark and play time go with it
        {
            string key = KeyOf(path);
            SetArgs(key, "");
            SetPlan(key, -1);
            if (Keys("games_fav").Contains(key)) Flip("games_fav", key);
            Dictionary<string, long> d = Played();
            if (d.Remove(key)) SavePlayed(d);
        }

        public static HashSet<string> Keys(string setting) { return new HashSet<string>(Settings.Get(setting, "").Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries)); }
        public static bool Flip(string setting, string key) // true: now in the set
        {
            HashSet<string> k = Keys(setting);
            bool on = k.Add(key);
            if (!on) k.Remove(key);
            Settings.Set(setting, string.Join("|", k));
            return on;
        }

        public static string Args(string key) { return Decode(Settings.Get("games_args", ""), 2).Where(r => r[0] == key).Select(r => r[1]).FirstOrDefault() ?? ""; }
        public static void SetArgs(string key, string args)
        {
            List<string[]> rows = Decode(Settings.Get("games_args", ""), 2);
            rows.RemoveAll(r => r[0] == key);
            if (!string.IsNullOrWhiteSpace(args)) rows.Add(new[] { key, args.Trim() });
            Settings.Set("games_args", Encode(rows));
        }

        // recent: last played first; name; played: most Steam play time first (Epic, Xbox and added games keep no play time, so they follow by last played)
        public static List<Game> Sorted(IEnumerable<Game> games, string mode)
        {
            if (mode == "name") return games.OrderBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
            if (mode == "played") return games.OrderByDescending(g => g.Minutes).ThenByDescending(g => g.Last).ThenBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
            return games.OrderByDescending(g => g.Last).ThenBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
        }

        public static string GuessName(string p)
        {
            try { return IsUrl(p) ? new Uri(p).Host : Path.GetFileNameWithoutExtension(p); } // shortcut: the file's name, not its product name; the owner can rename it
            catch (Exception) { return ""; }
        }

        // Steam's "run with launch options" link: steam://run/<id>//<options>/
        public static string SteamRun(string id, string args) { return "steam://run/" + id + "//" + Uri.EscapeDataString(args) + "/"; }

        // ---- covers from SteamGridDB (https://www.steamgriddb.com/api/v2): a vertical grid, 600x900. The key is the owner's own, kept in Credential Manager
        const string KeyName = "steamgriddb_key";
        static string CoverDir { get { return Path.Combine(Settings.Dir, "game-covers"); } }
        static bool fetching;
        static readonly object fetchLock = new object();

        public static bool HasCoverKey { get { return Creds.Get(KeyName) != ""; } }
        public static bool SaveCoverKey(string key) { return Creds.Set(KeyName, key); }

        // The file name for a game: a hash of its key (keys hold characters a file name can't)
        public static string CoverFile(string key, string ext)
        {
            using (var sha = System.Security.Cryptography.SHA1.Create())
                return Path.Combine(CoverDir, BitConverter.ToString(sha.ComputeHash(System.Text.Encoding.UTF8.GetBytes(key))).Replace("-", "").Substring(0, 24) + ext);
        }

        static string CachedCover(string key) { return SelectedArt(key, false); }
        static string ArtExtension(bool hero) { return hero ? ".hero" : ".img"; }
        static string CustomArt(string key, bool hero)
        {
            string path = ChoiceArt(key, hero);
            return File.Exists(path) ? path : null;
        }

        static string ChoiceArt(string key, bool hero) { return CoverFile(key, ArtExtension(hero) + ".chosen"); }

        static string SelectedArt(string key, bool hero)
        {
            string chosen = ChoiceArt(key, hero), automatic = CoverFile(key, ArtExtension(hero));
            return File.Exists(chosen) ? chosen : File.Exists(automatic) ? automatic : null;
        }

        internal static void SaveArtwork(Game game, bool hero, byte[] bytes)
        {
            string path = ChoiceArt(game.Key, hero);
            if (bytes == null) File.Delete(path);
            else
            {
                if (bytes.Length > 6 << 20 || !GameLibImage.Valid(bytes)) throw new InvalidDataException();
                Directory.CreateDirectory(CoverDir);
                string temp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
                try
                {
                    File.WriteAllBytes(temp, bytes);
                    if (File.Exists(path)) File.Replace(temp, path, null);
                    else File.Move(temp, path);
                }
                finally { if (File.Exists(temp)) File.Delete(temp); }
            }

        }

        internal static byte[] ArtworkFile(string path)
        {
            using (var input = File.OpenRead(path))
            {
                if (input.Length <= 0 || input.Length > 6 << 20) throw new InvalidDataException();
                byte[] bytes = new byte[(int)input.Length];
                int at = 0, got;
                while (at < bytes.Length && (got = input.Read(bytes, at, bytes.Length - at)) > 0) at += got;
                if (at != bytes.Length) throw new EndOfStreamException();
                return bytes;
            }
        }

        internal static IEnumerable<byte[]> ArtworkOptions(Game game, bool hero)
        {
            string key = Creds.Get(KeyName);
            if (key == "") yield break;
            string kind = hero ? "heroes" : "grids";
            string query = ArtQuery(hero);
            foreach (var url in ArtUrls(game, key, kind, query).Take(6))
            {
                byte[] bytes;
                try { bytes = Read(url, null, 6 << 20); }
                catch (WebException) { continue; }
                if (GameLibImage.Valid(bytes)) yield return bytes;
            }
        }

        static string ArtQuery(bool hero)
        {
            return (hero ? "?dimensions=1920x620" : "?dimensions=600x900") + "&types=static&nsfw=false&humor=false&mimes=image/png,image/jpeg";
        }

        // Looks up a cover for every game that has none and hasn't been tried (a ".none" file marks "SteamGridDB has nothing": not asked again, until the folder is cleared).
        // Run on a worker thread; at most 3 requests at a time; arrived() after each picture.
        public static void FetchCovers(Action arrived)
        {
            string key = Creds.Get(KeyName);
            if (key == "") return;
            lock (fetchLock) { if (fetching) return; fetching = true; }
            try
            {
                List<Game> todo = All.Where(g => g.Cover == null && !string.IsNullOrWhiteSpace(g.Name) && !File.Exists(CoverFile(g.Key, ".none"))).ToList();
                Game hero = HeroGame(All);
                if (hero != null && (HeroFile(hero) != null || File.Exists(CoverFile(hero.Key, ".heronone")))) hero = null;
                if (todo.Count == 0 && hero == null) return;
                Directory.CreateDirectory(CoverDir);
                bool denied = false;
                Parallel.ForEach(todo, new ParallelOptions { MaxDegreeOfParallelism = 3 }, g =>
                {
                    if (denied) return;
                    try
                    {
                        byte[] img = Art(g, key, "grids", ArtQuery(false));
                        if (img != null) { File.WriteAllBytes(CoverFile(g.Key, ".img"), img); g.Cover = CachedCover(g.Key); arrived(); }
                        else File.WriteAllBytes(CoverFile(g.Key, ".none"), new byte[0]);
                    }
                    catch (Exception e) { if (Refused(e)) denied = true; }
                });
                if (hero != null && !denied) // the wide banner for "Continue playing", for that one game
                    try
                    {
                        byte[] img = Art(hero, key, "heroes", ArtQuery(true));
                        if (img != null) { File.WriteAllBytes(CoverFile(hero.Key, ".hero"), img); arrived(); }
                        else File.WriteAllBytes(CoverFile(hero.Key, ".heronone"), new byte[0]);
                    }
                    catch (Exception e) { Refused(e); }
            }
            finally { lock (fetchLock) fetching = false; }
        }

        // Logs a failed request (status code only: no name, no key); true when the key was refused, so nothing more is asked
        static bool Refused(Exception e)
        {
            var w = e as WebException;
            var h = w != null ? w.Response as HttpWebResponse : null;
            Log.Write("game cover: " + (h != null ? ((int)h.StatusCode).ToString() : w != null ? w.Status.ToString() : e.GetType().Name));
            return h != null && (h.StatusCode == HttpStatusCode.Unauthorized || h.StatusCode == HttpStatusCode.Forbidden);
        }

        // The picture's bytes, or null when SteamGridDB has none for it. By Steam id when it's a Steam game, else (or when it doesn't know the id) by name
        // kind: "grids" (the tall cover) or "heroes" (the wide banner)
        static byte[] Art(Game g, string key, string kind, string query)
        {
            string url = ArtUrls(g, key, kind, query).FirstOrDefault();
            if (url == null) return null;
            byte[] bytes = Read(url, null, 6 << 20);
            return GameLibImage.Valid(bytes) ? bytes : null;
        }

        static List<string> ArtUrls(Game g, string key, string kind, string query)
        {
            if (g.Key.StartsWith("steam:") && Regex.IsMatch(g.Key.Substring(6), @"^\d{1,10}$"))
            {
                var urls = GridUrls(Api(key, "/" + kind + "/steam/" + g.Key.Substring(6) + query));
                if (urls.Count > 0) return urls;
            }
            int id = SearchId(Api(key, "/search/autocomplete/" + Uri.EscapeDataString(g.Name)));
            return id > 0 ? GridUrls(Api(key, "/" + kind + "/game/" + id + query)) : new List<string>();
        }

        static string Api(string key, string path) { byte[] b = Read("https://www.steamgriddb.com/api/v2" + path, key, 1 << 20, true); return b == null ? null : System.Text.Encoding.UTF8.GetString(b); }

        // One GET with a timeout, at most max bytes (more = null). 404 -> null when allowed; any other failure throws
        static byte[] Read(string url, string key, int max, bool nullOn404 = false)
        {
            ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; // TLS 1.2
            var req = (HttpWebRequest)WebRequest.Create(url);
            req.Timeout = req.ReadWriteTimeout = 10000;
            req.UserAgent = "Glass desktop";
            if (key != null) req.Headers["Authorization"] = "Bearer " + key;
            try
            {
                using (var res = req.GetResponse())
                using (Stream st = res.GetResponseStream())
                {
                    var ms = new MemoryStream();
                    var buf = new byte[16384];
                    int n;
                    while ((n = st.Read(buf, 0, buf.Length)) > 0) { ms.Write(buf, 0, n); if (ms.Length > max) return null; }
                    return ms.ToArray();
                }
            }
            catch (WebException e)
            {
                var h = e.Response as HttpWebResponse;
                if (nullOn404 && h != null && h.StatusCode == HttpStatusCode.NotFound) return null;
                throw;
            }
        }

        // {"success":true,"data":[{"id":5254,"name":"Fortnite"},...]}: the best match's id, 0 when none / not JSON
        public static int SearchId(string json)
        {
            try
            {
                var m = new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
                var list = m["data"] as System.Collections.ArrayList;
                if (list == null || list.Count == 0) return 0;
                var first = list[0] as Dictionary<string, object>;
                return first != null && first["id"] is int && (int)first["id"] > 0 ? (int)first["id"] : 0;
            }
            catch (Exception) { return 0; }
        }

        // {"success":true,"data":[{"url":"https://cdn2.steamgriddb.com/grid/....png",...},...]}: the first picture's address, only from steamgriddb.com over https; null otherwise
        public static string GridUrl(string json) { return GridUrls(json).FirstOrDefault(); }

        static List<string> GridUrls(string json)
        {
            var urls = new List<string>();
            try
            {
                var m = new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
                var list = m["data"] as System.Collections.ArrayList;
                if (list == null) return urls;
                foreach (object o in list)
                {
                    var d = o as Dictionary<string, object>;
                    string u = d != null && d.ContainsKey("url") ? d["url"] as string : null;
                    Uri uri;
                    if (u != null && u.Length < 500 && Uri.TryCreate(u, UriKind.Absolute, out uri) && uri.Scheme == "https" && (uri.Host == "steamgriddb.com" || uri.Host.EndsWith(".steamgriddb.com", StringComparison.OrdinalIgnoreCase))) urls.Add(u);
                }
            }
            catch (Exception) { }
            return urls.Distinct().ToList();
        }

        static bool SameStrings(string[] a, string[] b) { return a != null && a.Length == b.Length && a.Zip(b, (x, y) => x == y).All(t => t); }

        // A manifest as Epic writes it, for the self-check: header (41 bytes), then the meta section plain or zlib-packed; wide: strings as UTF-16
        static byte[] Manifest(bool zip, bool wide, string[] strings)
        {
            var meta = new MemoryStream();
            var w = new BinaryWriter(meta);
            w.Write(0u); w.Write((byte)0); w.Write(17); w.Write((byte)0); w.Write(0); // size (below), data version, feature level, is-file-data, app id
            foreach (string t in strings)
            {
                if (t == "") { w.Write(0); continue; }
                if (wide) { w.Write(-(t.Length + 1)); w.Write(System.Text.Encoding.Unicode.GetBytes(t)); w.Write((short)0); }
                else { w.Write(t.Length + 1); w.Write(System.Text.Encoding.ASCII.GetBytes(t)); w.Write((byte)0); }
            }
            byte[] m = meta.ToArray();
            BitConverter.GetBytes(m.Length).CopyTo(m, 0);
            byte[] stored = m;
            if (zip)
            {
                var z = new MemoryStream();
                z.WriteByte(0x78); z.WriteByte(0x9C);
                using (var def = new DeflateStream(z, CompressionMode.Compress, true)) def.Write(m, 0, m.Length);
                stored = z.ToArray();
            }
            var file = new MemoryStream();
            var h = new BinaryWriter(file);
            h.Write(0x44BEC00Cu); h.Write(41u); h.Write((uint)m.Length); h.Write((uint)stored.Length); h.Write(new byte[20]); h.Write((byte)(zip ? 1 : 0)); h.Write(21u);
            h.Write(stored);
            return file.ToArray();
        }

        public static string Check()
        {
            var rows = new List<string[]> { new[] { @"C:\Games\A|B,C\x.exe", "Name, with | and \u00e9 %", "" }, new[] { "https://x.test/?a=1&b=2", "Web", @"D:\c.png" } };
            List<string[]> back = Decode(Encode(rows), 3);
            bool ok = back.Count == 2 && back[0][0] == rows[0][0] && back[0][1] == rows[0][1] && back[0][2] == "" && back[1][2] == @"D:\c.png" && back[1][0] == rows[1][0] && Decode(Encode(new List<string[]>()), 3).Count == 0;
            ok &= KeyOf(@"C:\a|b.exe").IndexOf('|') < 0 && IsUrl("steam://rungameid/7") && !IsUrl(@"C:\x.exe") && GuessName(@"C:\g\Hades II.exe") == "Hades II" && GuessName("https://store.test/x") == "store.test";
            var a = new Game { Name = "a", Last = new DateTime(2026, 1, 1), Minutes = 5 }; var b = new Game { Name = "B", Last = new DateTime(2026, 2, 1), Minutes = 1 }; var c = new Game { Name = "c", Minutes = 9 };
            var all = new[] { a, b, c };
            ok &= string.Concat(Sorted(all, "recent").Select(g => g.Name)) == "Bac" && string.Concat(Sorted(all, "name").Select(g => g.Name)) == "aBc" && string.Concat(Sorted(all, "played").Select(g => g.Name)) == "caB";
            // the way back: saved text round-trips (a key with | , and %), rubbish is refused; a missing read waits, another mode stops, a game on waits
            string rk; int rr, rp;
            ok &= ParseRestore(RestoreText("manual:C:\\a|b,c.exe", 3, 0), out rk, out rr, out rp) && rk == "manual:C:\\a|b,c.exe" && rr == 3 && rp == 0
                && !ParseRestore("", out rk, out rr, out rp) && !ParseRestore("a,x,1", out rk, out rr, out rp) && !ParseRestore("a,-1,1", out rk, out rr, out rp) && !ParseRestore("a,1,2|b,1,2", out rk, out rr, out rp);
            ok &= RestoreStep(-1, 0, false) == "wait" && RestoreStep(0, 0, true) == "wait" && RestoreStep(0, 0, false) == "restore" && RestoreStep(2, 0, false) == "stop" && RestoreStep(2, 0, true) == "stop";
            ok &= PlanReady(0, 1, 0) && !PlanReady(0, 0, 0) && !PlanReady(0, -1, 0) &&
                PlanReady(2, 0, 2) && !PlanReady(1, 1, 0);
            ok &= RestoreResult(-1, 2, 0) == "wait" && RestoreResult(0, 2, 0) == "wait" &&
                RestoreResult(2, 2, 0) == "confirmed" && RestoreResult(1, 2, 0) == "stop";
            ok &= KeyBox.Check() && AddOffer.Check();
            var none = new HashSet<string>(); string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            ok &= Worth(@"C:\Users\x\AppData\Local\L\vodka.exe", TimeSpan.FromMinutes(40), false, none) && !Worth(@"C:\g\a.exe", TimeSpan.FromMinutes(4), false, none)
                && !Worth(@"C:\g\a.exe", TimeSpan.FromMinutes(40), true, none) && !Worth(@"C:\Program Files\x\Chrome.exe", TimeSpan.FromMinutes(40), false, none)
                && !Worth(winDir + @"\system32\a.exe", TimeSpan.FromMinutes(40), false, none) && !Worth(@"C:\g\a.exe", TimeSpan.FromMinutes(40), false, new HashSet<string> { KeyOf(@"C:\g\a.exe") }) && !Worth(null, TimeSpan.FromHours(1), false, none);
            ok &= SteamRun("12", "-windowed -w 1") == "steam://run/12//-windowed%20-w%201/";
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), win = Environment.GetFolderPath(Environment.SpecialFolder.Windows), dl = DownloadsDir();
            ok &= TooBroad(dl) && TooBroad(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)) && TooBroad(Path.Combine(win, "System32")) && TooBroad(home) && TooBroad(Path.GetPathRoot(win)) && !TooBroad(Path.Combine(dl, "SomeGame"));
            ok &= !NotTheGame.IsMatch("Spaceflight.exe") && NotTheGame.IsMatch("cefsharp.browsersubprocess.exe") && NotTheGame.IsMatch("UnityCrashHandler64.exe");
            ok &= new Game { Key = "manual:x.exe", Launch = "x.exe" }.TakesOptions && !new Game { Key = "manual:x.lnk", Launch = "x.lnk" }.TakesOptions && !new Game { Key = "manual:u", Launch = "https://x.test/a.exe" }.TakesOptions && new Game { Key = "steam:1" }.TakesOptions && !new Game { Key = "epic:1" }.TakesOptions;
            // Epic manifests: hand-built (plain, zlib-packed, UTF-16 strings), then rubbish that must give null without a crash, then a whole game folder
            string[] want = { "FortniteReleaseBuilds", "++Rel-1", "FortniteGame/Bin/Boot.exe", " -x" };
            ok &= SameStrings(EpicMeta(new MemoryStream(Manifest(false, false, want))), want) && SameStrings(EpicMeta(new MemoryStream(Manifest(true, false, want))), want) && SameStrings(EpicMeta(new MemoryStream(Manifest(false, true, want))), want);
            byte[] good = Manifest(false, false, want);
            var bad = new List<byte[]> { new byte[0], new byte[7], new byte[200], Manifest(false, false, want).Take(60).ToArray(), Manifest(true, false, want).Take(50).ToArray(), (byte[])good.Clone(), (byte[])good.Clone(), (byte[])good.Clone() };
            bad[5][0] ^= 0xFF;                                   // wrong magic
            BitConverter.GetBytes(int.MaxValue).CopyTo(bad[6], 41 + 4 + 1 + 4 + 1 + 4); // a string 2 GB long
            BitConverter.GetBytes(uint.MaxValue).CopyTo(bad[7], 4);                      // a header 4 GB long
            byte[] json = System.Text.Encoding.UTF8.GetBytes("{\"ManifestFileVersion\":\"013\",\"AppNameString\":\"" + want[0] + "\",\"BuildVersionString\":\"" + want[1] + "\",\"LaunchExeString\":\"" + want[2] + "\",\"LaunchCommand\":\"" + want[3] + "\"}");
            ok &= SameStrings(EpicMeta(new MemoryStream(json)), want);
            bad.Add(json.Take(40).ToArray());                                          // cut off
            bad.Add(System.Text.Encoding.UTF8.GetBytes("{\"AppNameString\":5,\"LaunchExeString\":\"a.exe\"}")); // a number where a name belongs
            bad.Add(System.Text.Encoding.UTF8.GetBytes("{"));
            foreach (byte[] junk in bad) ok &= EpicMeta(new MemoryStream(junk)) == null;
            string egs = Path.Combine(Path.GetTempPath(), "glass-epic-check-" + Guid.NewGuid().ToString("N"));
            try
            {
                string game = Path.Combine(egs, "Fortnite");
                Directory.CreateDirectory(Path.Combine(game, ".egstore"));
                Directory.CreateDirectory(Path.Combine(game, @"FortniteGame\Bin"));
                File.WriteAllBytes(Path.Combine(game, @"FortniteGame\Bin\Boot.exe"), new byte[10]);
                File.WriteAllBytes(Path.Combine(game, @".egstore\a.manifest"), Manifest(false, false, new[] { "Other", "1", "", "" })); // (an add-on chunk: no program)
                File.WriteAllBytes(Path.Combine(game, @".egstore\b.manifest"), Manifest(true, false, want));
                Game e = EpicFolder(game);
                ok &= e != null && e.Key == "epic:Fortnite" && e.Name == "Fortnite" && e.Launch == "com.epicgames.launcher://apps/Fortnite?action=launch&silent=true" && e.Folder == game && e.Icon == Path.Combine(game, @"FortniteGame\Bin\Boot.exe");
                File.WriteAllBytes(Path.Combine(game, @".egstore\b.manifest"), Manifest(true, false, new[] { "G", "1", "../../evil.exe", "" })); // (a program outside the game's folder)
                ok &= EpicFolder(game) == null;
            }
            catch (Exception) { ok = false; }
            finally { try { Directory.Delete(egs, true); } catch (Exception) { } }
            // play time, the hero, plans' game test
            long nowSec = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            string sessions = Encode(new List<string[]> { new[] { "a:1", (nowSec - 86400).ToString(), "30" }, new[] { "a:1", (nowSec - 10 * 86400).ToString(), "60" }, new[] { "b|2", (nowSec - 2 * 86400).ToString(), "20" }, new[] { "b|2", "x", "5" } });
            Dictionary<string, int> wk, tot;
            Tally(sessions, Encode(new List<string[]> { new[] { "a:1", "200" } }), nowSec - 7 * 86400, out wk, out tot);
            ok &= wk.Count == 2 && wk["a:1"] == 30 && wk["b|2"] == 20 && tot.Count == 1 && tot["a:1"] == 200;
            ok &= Duration(25) == "25 min" && Duration(60) == "1 h" && Duration(270) == "4.5 h" && Duration(155160) == "2,586 h";
            var today = new DateTime(2026, 12, 12);
            ok &= Ago(today, today) == "today" && Ago(today.AddDays(-1), today) == "yesterday" && Ago(today.AddDays(-3), today) == "3 days ago" && Ago(new DateTime(2026, 1, 2), today) == "on 2 Jan 2026";
            ok &= HeroGame(new[] { new Game { Key = "x1", Last = new DateTime(1970, 1, 1) }, new Game { Key = "x2", Last = new DateTime(2026, 12, 1) }, new Game { Key = "x3", Last = new DateTime(2026, 12, 10) } }).Key == "x3" && HeroGame(new[] { new Game { Key = "x1", Last = new DateTime(1970, 1, 1) }, new Game { Key = "x4" } }) == null;
            ok &= new Game { Key = "steam:1", Folder = @"C:\g" }.Watchable && !new Game { Key = "steam:1" }.Watchable && new Game { Key = "manual:x.exe", Launch = @"C:\g\x.exe" }.Watchable && !new Game { Key = "manual:x.lnk", Launch = @"C:\g\x.lnk" }.Watchable && !new Game { Key = "manual:u", Launch = "https://x.test/a.exe" }.Watchable;
            // SteamGridDB answers
            ok &= GridUrl("{\"success\":true,\"data\":[{\"id\":1,\"url\":\"https://cdn2.steamgriddb.com/grid/a.png\"},{\"id\":2,\"url\":\"https://cdn2.steamgriddb.com/grid/b.png\"}]}") == "https://cdn2.steamgriddb.com/grid/a.png"
                && GridUrl("{\"data\":[{\"url\":\"http://cdn2.steamgriddb.com/x.png\"},{\"url\":\"https://evil.test/x.png\"},{\"url\":\"https://evilsteamgriddb.com/x.png\"},{\"id\":3},{\"url\":\"https://cdn2.steamgriddb.com/ok.png\"}]}") == "https://cdn2.steamgriddb.com/ok.png"
                && GridUrl("not json") == null && GridUrl("{\"data\":5}") == null && GridUrl("{\"data\":[]}") == null && GridUrl("{}") == null && GridUrl("") == null && GridUrl(null) == null
                && SearchId("{\"success\":true,\"data\":[{\"id\":5254,\"name\":\"Fortnite\"}]}") == 5254 && SearchId("{\"data\":[]}") == 0 && SearchId("{\"data\":[{\"id\":\"x\"}]}") == 0 && SearchId("[") == 0 && SearchId(null) == 0
                && CoverFile("epic:Fortnite", ".img") == CoverFile("epic:Fortnite", ".img") && CoverFile("epic:Fortnite", ".img") != CoverFile("epic:Other", ".img") && !GameLibImage.Valid(new byte[500]) && !GameLibImage.Valid(null);
            string tmp = Path.Combine(Path.GetTempPath(), "glass-games-check-" + Guid.NewGuid().ToString("N"));
            try
            {
                string nested = Path.Combine(tmp, @"Indie Pack 1.2\My_Game"), plain = Path.Combine(tmp, "Tools");
                Directory.CreateDirectory(nested);
                Directory.CreateDirectory(plain);
                File.WriteAllBytes(Path.Combine(nested, "UnityPlayer.dll"), new byte[10]);
                File.WriteAllBytes(Path.Combine(nested, "My_Game.exe"), new byte[500]);
                File.WriteAllBytes(Path.Combine(nested, "UnityCrashHandler64.exe"), new byte[900]); // (bigger, but not the game)
                File.WriteAllBytes(Path.Combine(nested, "unins000.exe"), new byte[900]);
                File.WriteAllBytes(Path.Combine(plain, "Tool.exe"), new byte[500]);
                var got = new List<Game>();
                foreach (string sub in Directory.GetDirectories(tmp)) Walk(sub, 2, got, new[] { 100 });
                ok &= got.Count == 1 && got[0].Name == "My Game" && got[0].Launch == Path.Combine(nested, "My_Game.exe") && got[0].IsFound && got[0].Folder == nested; // (an app with no engine files is no game)
            }
            catch (Exception) { ok = false; }
            finally { try { Directory.Delete(tmp, true); } catch (Exception) { } }
            return (ok ? "PASS" : "FAIL") + " games: saved entries round-trip, sort orders, launch link, play time, hero, cover lookups, Epic manifests (binary and JSON), too-wide folders, options only for programs, loose games found by their engine files";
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
            if (gamingPending) return;
            if (!gaming || Charge.GamingReady()) { Launch(g, !gaming); return; }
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
                    if (ready) Launch(g, false); // (Gaming mode is the plan for this launch)
                    else GamingFailed("G-Helper did not confirm the Gaming power mode and Standard GPU mode.");
                }));
            });
        }

        static void GamingFailed(string detail)
        {
            Log.Write("gaming mode: " + detail);
            Banner.Pop(new Note { App = "Games", Title = "Couldn't switch to Gaming mode", Body = "Use Play with current settings from the game's menu.", When = DateTime.Now });
        }

        // usePlan: the game's own ModePicker plan (if it has one) goes first and is given back when the game quits. Never switched while a game is already running
        static void Launch(Game g, bool usePlan)
        {
            int slot = usePlan && g.Watchable ? Plan(g.Key) : -1;
            string exe = slot >= 0 ? StatusMenus.ModePickerExe() : null;
            if (slot < 0) { Start(g); if (g.Watchable) Watch(g, -1, -1, null); return; }
            if (exe == null) { PlanFailed(); return; }
            int plan = slot;
            gamingPending = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                int restore = -1;
                bool ready = false;
                try
                {
                    int now, gpu;
                    if (Charge.PowerSnapshot(out now, out gpu))
                    {
                        ready = PlanReady(now, gpu, plan);
                        if (!ready && !Glass.Focus.GameInSession() && StatusMenus.SetPowerMode(exe, plan))
                        {
                            if (now != plan) { restore = now; SaveRestore(g.Key, restore, plan); }
                            for (int i = 0; i <= 32; i++)
                            {
                                if (Charge.PowerSnapshot(out now, out gpu) && PlanReady(now, gpu, plan)) { ready = true; break; }
                                if (i < 32) Thread.Sleep(250);
                            }
                            // A partial switch changed the slot, but not the required GPU mode. Give the slot back.
                            if (!ready && restore >= 0) RequestRestore(g.Key, restore, plan, exe);
                        }
                    }
                }
                catch (Exception e) { Log.Write("game plan: " + e.GetType().Name); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    gamingPending = false;
                    if (!ready) { PlanFailed(); return; }
                    if (restore >= 0) GameSession.PlanSwitched(StatusMenus.ModeName(plan));
                    Start(g);
                    Watch(g, restore, plan, exe);
                }));
            });
        }

        internal static void PlayCurrent(Game g) { if (!gamingPending) Launch(g, false); }

        static void PlanFailed()
        {
            Banner.Pop(new Note { App = "Games", Title = "Couldn't confirm the game's power plan",
                Body = "Use Play with current settings to launch without the plan.", When = DateTime.Now });
        }

        // ---- watching a started game: how long it runs (play time), and its plan back when it has quit
        static readonly HashSet<string> watching = new HashSet<string>();

        static void Watch(Game g, int restore, int plan, string exe)
        {
            lock (watching) if (!watching.Add(g.Key)) return; // (already watched: it was running)
            new Thread(() =>
            {
                try { WatchLoop(g, restore, plan, exe); }
                catch (Exception e) { Log.Write("game watch: " + e.GetType().Name); }
                finally { lock (watching) watching.Remove(g.Key); }
            }) { IsBackground = true, Priority = ThreadPriority.BelowNormal, Name = "game watch" }.Start();
        }

        static void WatchLoop(Game g, int restore, int plan, string exe)
        {
            DateTime launched = DateTime.UtcNow, first = DateTime.MinValue, seen = DateTime.MinValue;
            int misses = 0;
            while (true)
            {
                Thread.Sleep(5000);
                if (IsRunning(g)) { if (first == DateTime.MinValue) first = DateTime.UtcNow; seen = DateTime.UtcNow; misses = 0; }
                else if (first == DateTime.MinValue) { if ((DateTime.UtcNow - launched).TotalSeconds > 150) break; } // (it never showed up: a launcher that was cancelled)
                else if (++misses >= 3) break;
            }
            if (first != DateTime.MinValue) AddPlayed(g.Key, first, (int)Math.Round((seen - first).TotalMinutes));
            if (restore >= 0 && exe != null) RestoreLoop(g.Key, restore, plan, exe);
        }

        // The plan comes back unless the owner changed it meanwhile; not while another game is on
        // shortcut: gives up after 3 hours of waiting (G-Helper gone, or games back to back), then the saved way back stays for the next start
        static void RestoreLoop(string key, int restore, int plan, string exe)
        {
            for (int i = 0; i < 1080; i++)
            {
                int now, gpu;
                Charge.PowerSnapshot(out now, out gpu);
                string step = RestoreStep(now, plan, Glass.Focus.GameInSession());
                if (step == "restore") { RequestRestore(key, restore, plan, exe); return; }
                if (step == "stop") { GameSession.PlanRestored(null); ClearRestore(key, restore, plan); return; }
                Thread.Sleep(10000);
            }
        }

        // A failed launch uses the same bounded request as the watcher. It must not enter the
        // three-hour watcher loop or keep the launch buttons busy if another game starts.
        static void RequestRestore(string key, int restore, int plan, string exe)
        {
            int now, gpu;
            if (Glass.Focus.GameInSession() || !Charge.PowerSnapshot(out now, out gpu) || now != plan ||
                !StatusMenus.SetPowerMode(exe, restore)) return;
            for (int attempt = 0; attempt <= 32; attempt++)
            {
                Charge.PowerSnapshot(out now, out gpu);
                string result = RestoreResult(now, restore, plan);
                if (result != "wait")
                {
                    GameSession.PlanRestored(result == "confirmed" ? StatusMenus.ModeName(restore) : null);
                    ClearRestore(key, restore, plan);
                    return;
                }
                if (attempt < 32) Thread.Sleep(250);
            }
            Log.Write("game restore: G-Helper has not confirmed the previous plan; kept the restore record");
        }

        // One look: "wait" (config unreadable for a moment, or a game is on), "stop" (the owner chose another mode: leave it), "restore"
        public static string RestoreStep(int now, int plan, bool gameOn)
        {
            if (now < 0 || (now == plan && gameOn)) return "wait";
            return now == plan ? "restore" : "stop";
        }

        // G-Helper has switched: the mode, and the RTX on (not Eco) for the modes that use it (Gaming, Turbo, Gaming on battery)
        public static bool PlanReady(int mode, int gpu, int plan) { return mode == plan && (gpu > 0 || (plan != 0 && plan != 1 && plan != 5)); }

        static string RestoreResult(int now, int restore, int plan)
        {
            return now < 0 || now == plan ? "wait" : now == restore ? "confirmed" : "stop";
        }

        // games_restore: "key,restore,plan" (Encode's form), one row; the ModePicker path is not kept (the setting file isn't trusted to name a program)
        public static string RestoreText(string key, int restore, int plan) { return Encode(new List<string[]> { new[] { key, restore.ToString(), plan.ToString() } }); }
        public static bool ParseRestore(string text, out string key, out int restore, out int plan)
        {
            key = null; restore = plan = -1;
            List<string[]> rows = Decode(text ?? "", 3);
            return rows.Count == 1 && int.TryParse(rows[0][1], out restore) && int.TryParse(rows[0][2], out plan) && restore >= 0 && plan >= 0 && (key = rows[0][0]).Length > 0;
        }
        static void SaveRestore(string key, int restore, int plan) { Settings.Set("games_restore", RestoreText(key, restore, plan)); } // (Settings has its own lock: any thread)
        static void ClearRestore(string key, int restore, int plan)
        {
            string k; int r, p;
            if (ParseRestore(Settings.Get("games_restore", ""), out k, out r, out p) &&
                k == key && r == restore && p == plan) Settings.Set("games_restore", "");
        }

        static bool resumed;

        // Glass started with a way back saved: its game was running when Glass restarted (or Glass was closed meanwhile). Watched again; called after a scan
        static void ResumeRestore()
        {
            if (resumed) return;
            resumed = true;
            string key; int restore, plan;
            string exe = StatusMenus.ModePickerExe();
            if (exe == null || !ParseRestore(Settings.Get("games_restore", ""), out key, out restore, out plan)) return;
            Game g = All.FirstOrDefault(x => x.Key == key);
            if (g != null && g.Watchable) { Watch(g, restore, plan, exe); return; }
            new Thread(() => { try { RestoreLoop(key, restore, plan, exe); } catch (Exception e) { Log.Write("game restore: " + e.GetType().Name); } }) { IsBackground = true, Name = "game restore" }.Start();
        }

        static bool IsRunning(Game g)
        {
            string folder = g.Folder != null ? g.Folder.TrimEnd('\\') + "\\" : null;
            foreach (System.Diagnostics.Process p in Process.GetProcesses())
                try
                {
                    string path = Native.ProcessPath(p.Id);
                    if (path != null && ((folder != null && path.StartsWith(folder, StringComparison.OrdinalIgnoreCase)) || path.Equals(g.Launch, StringComparison.OrdinalIgnoreCase))) return true;
                }
                catch (Exception) { }
                finally { p.Dispose(); }
            return false;
        }

        static readonly object sessionLock = new object();

        // One finished run: kept as a session (for "this week") and added to the game's total
        public static void AddPlayed(string key, DateTime startUtc, int minutes)
        {
            if (minutes < 1) return;
            lock (sessionLock)
            {
                List<string[]> sessions = Decode(Settings.Get("games_sessions", ""), 3);
                sessions.Add(new[] { key, new DateTimeOffset(startUtc, TimeSpan.Zero).ToUnixTimeSeconds().ToString(), minutes.ToString() });
                Settings.Set("games_sessions", Encode(sessions.Skip(Math.Max(0, sessions.Count - 300)).ToList()));
                List<string[]> totals = Decode(Settings.Get("games_total", ""), 2);
                string[] row = totals.FirstOrDefault(r => r[0] == key);
                int old;
                if (row == null) totals.Add(new[] { key, minutes.ToString() });
                else { int.TryParse(row[1], out old); row[1] = (old + minutes).ToString(); }
                Settings.Set("games_total", Encode(totals));
            }
        }

        // Minutes per game in the last week (sessions that started after cutoff, unix seconds) and in total
        public static void Tally(string sessions, string totals, long cutoff, out Dictionary<string, int> week, out Dictionary<string, int> total)
        {
            week = new Dictionary<string, int>();
            total = new Dictionary<string, int>();
            foreach (string[] r in Decode(sessions, 3))
            {
                long start; int m;
                if (long.TryParse(r[1], out start) && int.TryParse(r[2], out m) && m > 0 && start >= cutoff) { int w; week.TryGetValue(r[0], out w); week[r[0]] = w + m; }
            }
            foreach (string[] r in Decode(totals, 2)) { int m; if (int.TryParse(r[1], out m) && m > 0) total[r[0]] = m; }
        }

        // ---- plans: a ModePicker power mode (G-Helper slot) a game can ask for
        public static Dictionary<string, int> Plans()
        {
            var d = new Dictionary<string, int>();
            foreach (string[] r in Decode(Settings.Get("games_plan", ""), 2)) { int slot; if (int.TryParse(r[1], out slot) && slot >= 0) d[r[0]] = slot; }
            return d;
        }

        public static int Plan(string key) { int slot; return Plans().TryGetValue(key, out slot) ? slot : -1; }

        public static void SetPlan(string key, int slot)
        {
            List<string[]> rows = Decode(Settings.Get("games_plan", ""), 2);
            rows.RemoveAll(r => r[0] == key);
            if (slot >= 0) rows.Add(new[] { key, slot.ToString() });
            Settings.Set("games_plan", Encode(rows));
        }

        // "⚡ Turbo + RTX on"; null when there's no plan (or G-Helper no longer has that slot)
        public static string PlanText(int slot) { return slot < 0 ? null : PlanName(slot, "⚡ "); }

        public static string PlanName(int slot, string lead)
        {
            KeyValuePair<string, int> m = StatusMenus.PowerModes().FirstOrDefault(x => x.Value == slot);
            if (m.Key == null) return null;
            string gpu = StatusMenus.Gpu(slot, m.Key);
            return lead + m.Key + (gpu != null ? " + " + gpu : "");
        }

        // The folder to show for a game
        public static string FolderOf(Game g)
        {
            if (!string.IsNullOrEmpty(g.Folder) && Directory.Exists(g.Folder)) return g.Folder;
            return g.IsManual || g.IsFound ? (g.Launch != null && !IsUrl(g.Launch) && File.Exists(g.Launch) ? Path.GetDirectoryName(g.Launch) : null) : null;
        }

        // "2,586 h", "4.5 h", "25 min"
        public static string Duration(int minutes)
        {
            if (minutes < 60) return minutes + " min";
            double h = minutes / 60.0;
            var inv = System.Globalization.CultureInfo.InvariantCulture;
            return h < 10 && minutes % 60 != 0 ? h.ToString("0.0", inv) + " h" : Math.Round(h).ToString("#,0", inv) + " h";
        }

        public static string Ago(DateTime then, DateTime now)
        {
            int days = (int)(now.Date - then.Date).TotalDays;
            return days <= 0 ? "today" : days == 1 ? "yesterday" : days < 30 ? days + " days ago" : "on " + then.ToString("d MMM yyyy", System.Globalization.CultureInfo.InvariantCulture);
        }

        // The game for "Continue playing": the one played last (not a hidden one; a game never played has no date, or Steam's 1970)
        public static Game HeroGame(IEnumerable<Game> games)
        {
            HashSet<string> hide = Keys("games_hidden");
            return games.Where(g => g.Last.Year > 2000 && !hide.Contains(g.Key)).OrderByDescending(g => g.Last).FirstOrDefault();
        }

        public static string HeroFile(Game g) { return g == null ? null : SelectedArt(g.Key, true); }

        static void Start(Game g)
        {
            Dictionary<string, long> d = Played();
            d[g.Key] = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            SavePlayed(d);
            string args = Args(g.Key);
            if (g.IsManual || g.IsFound) LaunchFile(g.Launch, args);
            else if (args != "" && g.Key.StartsWith("steam:")) Catalog.Open(SteamRun(g.Key.Substring(6), args));
            else Catalog.Open(g.Launch); // (Epic and Xbox take no options)
        }

        // Through Explorer, so the game doesn't run as admin like Glass; Explorer can't pass options, so with options a program is started as the signed-in user another way.
        // Never as admin: when that fails (Explorer restarting) the program starts by itself, without its options
        static void LaunchFile(string path, string args)
        {
            if (args == "" || IsUrl(path) || !path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) { Catalog.Open(path); return; }
            if (Native.RunAsUser(path, args)) return;
            Log.Write("game launch: couldn't start as the signed-in user, started without options");
            Catalog.Open(path);
        }

        public static string Hours(int minutes)
        {
            if (minutes <= 0) return null;
            return Duration(minutes) + " played";
        }
    }

    static class GameLibImage
    {
        // Something WPF can decode as a picture of a sensible size (decoded on this worker thread, nothing kept)
        public static bool Valid(byte[] bytes)
        {
            if (bytes == null || bytes.Length < 100) return false;
            try
            {
                var b = new BitmapImage();
                b.BeginInit();
                b.StreamSource = new MemoryStream(bytes);
                b.DecodePixelWidth = 16;
                b.CacheOption = BitmapCacheOption.OnLoad;
                b.EndInit();
                return b.PixelWidth > 0;
            }
            catch (Exception) { return false; }
        }
    }

    // ---------------------------------------------------------------- the Games window

    public class GamesWindow : GlassWindow
    {
        static GamesWindow current;
        static readonly Brush Red = Frozen(Color.FromRgb(255, 95, 87)), Gold = Frozen(Color.FromRgb(255, 204, 0)), Blue = Frozen(Color.FromRgb(10, 132, 255));
        readonly StackPanel body = new StackPanel();
        readonly DockPanel chipRow = new DockPanel { LastChildFill = false, Margin = new Thickness(0, 0, 0, 14) };
        readonly TextBlock count;
        readonly double heroW;
        bool hiding;
        Window editor;      // the add / edit / details box while it's open: clicking into it must not hide this window
        bool dialog;        // a folder picker or the key box is open: same
        string filter = "all";
        const double CoverW = 150, CoverH = 225, HeroH = 196;

        static Brush Frozen(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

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
            Rect work = SystemParameters.WorkArea;
            double w = Math.Min(1060, Math.Max(240, work.Width - 40)), h = Math.Min(700, Math.Max(190, work.Height - 40 - 2 * Shadow));
            GlassWidth = w;
            Height = h + 2 * Shadow;
            Root.Height = h;
            heroW = w - 44 - 12; // the column's width (margins 28 + 16), less the hero's own side margins
            var col = new DockPanel { Margin = new Thickness(28, 20, 16, 16) };
            var head = new DockPanel { Margin = new Thickness(0, 0, 0, 14), LastChildFill = false };
            var red = new System.Windows.Shapes.Ellipse { Width = 12, Height = 12, Fill = Red, Cursor = Cursors.Hand, ToolTip = "Close", VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 16, 0) }; // (the close light, as in Settings)
            red.MouseLeftButtonUp += (s, e) => HideAnimated();
            head.Children.Add(red);
            head.Children.Add(new TextBlock { Text = "Games", FontFamily = Theme.Display, FontSize = 26, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary });
            count = new TextBlock { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(12, 0, 0, 5) };
            head.Children.Add(count);
            FrameworkElement options = Pill("", "Options", Options), add = Pill("", "Add game", () => Edit(null, true));
            DockPanel.SetDock(options, System.Windows.Controls.Dock.Right);
            DockPanel.SetDock(add, System.Windows.Controls.Dock.Right);
            head.Children.Add(options);
            head.Children.Add(add);
            DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);
            col.Children.Add(head);
            DockPanel.SetDock(chipRow, System.Windows.Controls.Dock.Top);
            col.Children.Add(chipRow);
            col.Children.Add(Theme.Rubber(new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly }));
            Root.Children.Add(col);
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape && editor == null) { HideAnimated(); e.Handled = true; } };
            Deactivated += (s, e) => { if (editor == null && !dialog) AppMenu.OnDeactivated(this, HideAnimated, () => hiding); }; // (its right-click menu takes the focus; so does the editor)
        }

        void Open()
        {
            hiding = false;
            Rect work = SystemParameters.WorkArea;
            Left = work.Left + (work.Width - Width) / 2;
            Top = work.Top + (work.Height - Height) / 2;
            Build(GameLib.All); // what was found last time, at once; a fresh scan follows
            Show();
            Native.TakeForeground(Handle);
            Activate();
            SpringIn(0.95);
            Rescan(false, true);
        }

        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            hiding = true;
            SpringOut(0.97, () => { Hide(); hiding = false; body.Children.Clear(); built = null; Native.TrimMemory(); }); // covers dropped: memory back
        }

        // --shot: open with the library scanned right now
        public static void OpenForShot() { GameLib.Scan(); Toggle(); }

        // A scan on a worker thread (it reads Steam's files and the game folders), then the grid; force: looked for again from scratch
        // covers: then ask SteamGridDB for the covers still missing (only when the window opens, or a key was just entered)
        void Rescan(bool force, bool covers = false)
        {
            if (force) built = null;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                GameLib.Scan(force);
                Dispatcher.BeginInvoke(new Action(() => { if (IsVisible) Build(GameLib.All); })); // (the newest scan's list, whichever finished last)
                if (covers) GameLib.FetchCovers(() => Dispatcher.BeginInvoke(new Action(CoverArrived)));
            });
        }

        bool coversPending;

        // Covers come in one by one: the grid is redrawn once they've stopped coming for a moment
        void CoverArrived()
        {
            if (coversPending) return;
            coversPending = true;
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1200) };
            t.Tick += (s, e) => { t.Stop(); coversPending = false; if (IsVisible && !hiding) Rebuild(); };
            t.Start();
        }

        void Rebuild() { built = null; Build(GameLib.All); }

        string built; // what the grid shows, so a fresh scan only rebuilds when something changed

        static string StoreOf(Game g) { return g.Key.StartsWith("steam:") ? "steam" : g.Key.StartsWith("epic:") ? "epic" : g.Key.StartsWith("xbox:") ? "xbox" : "other"; }

        void Build(List<Game> games)
        {
            HashSet<string> fav = GameLib.Keys("games_fav"), hide = GameLib.Keys("games_hidden");
            bool showHidden = Settings.On("games_showhidden", false);
            string sort = Settings.Get("games_sort", "recent");
            Dictionary<string, int> plans = GameLib.Plans();
            List<Game> visible = games.Where(g => showHidden || !hide.Contains(g.Key)).ToList();
            var counts = new Dictionary<string, int> { { "steam", 0 }, { "epic", 0 }, { "xbox", 0 }, { "other", 0 } };
            foreach (Game g in visible) counts[StoreOf(g)]++;
            if (filter == "other" && counts["other"] == 0) filter = "all";
            BuildChips(visible.Count, counts, sort);
            List<Game> shown = GameLib.Sorted(visible.Where(g => filter == "all" || StoreOf(g) == filter), sort);
            Game hero = GameLib.HeroGame(visible);
            string sig = sort + showHidden + filter + string.Join("|", fav) + Settings.Get("games_plan", "") + (hero != null ? hero.Key + GameLib.HeroFile(hero) + hero.Last.Ticks + hero.WeekMinutes + hero.Cover : "")
                + "#" + string.Join("|", shown.Select(x => x.Key + x.Minutes + x.WeekMinutes + x.Name + x.Cover + hide.Contains(x.Key)));
            if (sig == built && body.Children.Count > 0) return;
            built = sig;
            body.Children.Clear();
            int hidden = games.Count(g => hide.Contains(g.Key));
            count.Text = visible.Count == 0 ? "No games yet: Add game, or install one" : shown.Count + (shown.Count == 1 ? " game" : " games") + (hidden > 0 && !showHidden ? ", " + hidden + " hidden" : "");
            if (hero != null) body.Children.Add(Hero(hero, plans));
            var recentlyPlayed = shown.Where(g => g.Last != DateTime.MinValue).OrderByDescending(g => g.Last).Take(3).ToList();
            if (recentlyPlayed.Count > 0)
            {
                body.Children.Add(Label("Recently played"));
                var recent = new WrapPanel { Margin = new Thickness(0, 0, 0, 14) };
                foreach (var game in recentlyPlayed) recent.Children.Add(Pill("\uE768", game.Name, () => Hold(new GameDetails(game, () => { HideAnimated(); GameLib.Play(game, false); }))));
                body.Children.Add(recent);
            }
            List<Game> favs = shown.Where(g => fav.Contains(g.Key)).ToList(), rest = shown.Where(g => !fav.Contains(g.Key)).ToList();
            if (favs.Count > 0)
            {
                body.Children.Add(Label("Favourites"));
                body.Children.Add(Wrap(favs, fav, hide, plans));
                if (rest.Count > 0) body.Children.Add(Label("All games"));
            }
            if (rest.Count > 0) body.Children.Add(Wrap(rest, fav, hide, plans));
        }

        // All 4 / Steam 3 / Epic 1 / Xbox 0 (/ Other 2), and the sort on the right
        void BuildChips(int all, Dictionary<string, int> counts, string sort)
        {
            chipRow.Children.Clear();
            FrameworkElement sortChip = Chip("Sort: " + (sort == "name" ? "name" : sort == "played" ? "hours" : "recent") + " ▾", false, SortMenu);
            sortChip.Margin = new Thickness(0);
            DockPanel.SetDock(sortChip, System.Windows.Controls.Dock.Right);
            chipRow.Children.Add(sortChip);
            var list = new StackPanel { Orientation = Orientation.Horizontal };
            list.Children.Add(Chip("All " + all, filter == "all", () => SetFilter("all")));
            foreach (string[] c in new[] { new[] { "steam", "Steam" }, new[] { "epic", "Epic" }, new[] { "xbox", "Xbox" }, new[] { "other", "Other" } })
            {
                string id = c[0];
                if (id == "other" && counts[id] == 0) continue;
                list.Children.Add(Chip(c[1] + " " + counts[id], filter == id, () => SetFilter(id)));
            }
            chipRow.Children.Add(list);
        }

        void SetFilter(string f) { filter = f; Rebuild(); }

        static FrameworkElement Chip(string text, bool on, Action run)
        {
            var b = new Border
            {
                CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 5, 14, 6), Margin = new Thickness(0, 0, 8, 0), Cursor = Cursors.Hand,
                Child = new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 12.5, FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal, Foreground = on ? Brushes.Black : Theme.Primary }
            };
            if (on) b.Background = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255)); else Theme.Hover(b, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => run();
            return b;
        }

        static FrameworkElement Label(string text) { return new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Secondary, Margin = new Thickness(8, 0, 0, 6) }; }

        FrameworkElement Wrap(List<Game> games, HashSet<string> fav, HashSet<string> hide, Dictionary<string, int> plans)
        {
            var wrap = new WrapPanel { Margin = new Thickness(6, 10, 0, 0) }; // (room for a cover to lift and swell without being cut off)
            foreach (Game g in games) wrap.Children.Add(Card(g, fav.Contains(g.Key), hide.Contains(g.Key), plans.ContainsKey(g.Key)));
            return wrap;
        }

        // ---- "Continue playing": the game played last, on a wide banner (SteamGridDB's hero when there is one, else its cover, soft)
        FrameworkElement Hero(Game g, Dictionary<string, int> plans)
        {
            var root = new Grid { Width = heroW, Height = HeroH, Margin = new Thickness(6, 4, 0, 20), Background = Brushes.Transparent };
            root.Clip = new RectangleGeometry(new Rect(0, 0, heroW, HeroH), 18, 18);
            root.Children.Add(new Border { Background = new LinearGradientBrush(Color.FromRgb(58, 62, 86), Color.FromRgb(28, 29, 38), 0) });
            var img = new Image { Stretch = Stretch.UniformToFill, Opacity = 0 };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.Linear);
            root.Children.Add(img);
            string art = GameLib.HeroFile(g), cover = g.Cover;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                // No banner: the cover decoded tiny and stretched wide is a soft, blurred wash of its colours
                ImageSource src = art != null ? Load(art, 1100) : Load(cover, 64);
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { if (img.IsLoaded && src != null) { img.Source = src; Fade(img, 1, 260); } }));
            });
            var shade = new LinearGradientBrush { StartPoint = new Point(0, 0.5), EndPoint = new Point(1, 0.5) }; // dark on the left, where the words are
            shade.GradientStops.Add(new GradientStop(Color.FromArgb(240, 0, 0, 0), 0));
            shade.GradientStops.Add(new GradientStop(Color.FromArgb(200, 0, 0, 0), 0.42));
            shade.GradientStops.Add(new GradientStop(Color.FromArgb(40, 0, 0, 0), 1));
            root.Children.Add(new Border { Background = shade, IsHitTestVisible = false });
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(32, 0, 0, 0), MaxWidth = heroW * 0.62 };
            text.Children.Add(new TextBlock { Text = "CONTINUE PLAYING", FontFamily = Theme.Text, FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = new SolidColorBrush(Color.FromArgb(170, 255, 255, 255)) });
            text.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Display, FontSize = 32, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 2, 0, 4) });
            var parts = new List<string>();
            if (g.Minutes > 0) parts.Add(GameLib.Duration(g.Minutes) + " total");
            if (g.WeekMinutes > 0) parts.Add(GameLib.Duration(g.WeekMinutes) + " this week");
            parts.Add("last played " + GameLib.Ago(g.Last, DateTime.Now));
            text.Children.Add(new TextBlock { Text = string.Join(" · ", parts), FontFamily = Theme.Text, FontSize = 13, Foreground = new SolidColorBrush(Color.FromArgb(205, 255, 255, 255)), Margin = new Thickness(0, 0, 0, 14) });
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            var play = new StackPanel { Orientation = Orientation.Horizontal };
            play.Children.Add(Dropdown.Glyph("", 13, Brushes.White));
            play.Children.Add(new TextBlock { Text = "Play", FontFamily = Theme.Text, FontSize = 14, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White, Margin = new Thickness(7, 0, 0, 1) });
            var playBtn = new Border { CornerRadius = new CornerRadius(18), Padding = new Thickness(20, 8, 22, 9), Background = Blue, Child = play, Cursor = Cursors.Hand, ToolTip = "Play" };
            playBtn.MouseLeftButtonUp += (s, e) => { e.Handled = true; HideAnimated(); GameLib.Play(g, false); };
            row.Children.Add(playBtn);
            if (g.Watchable)
            {
                int slot;
                string plan = plans.TryGetValue(g.Key, out slot) ? GameLib.PlanText(slot) : null;
                var chip = new Border
                {
                    CornerRadius = new CornerRadius(18), Padding = new Thickness(15, 8, 15, 9), Margin = new Thickness(10, 0, 0, 0), Cursor = Cursors.Hand, ToolTip = "The power plan this game starts with",
                    Background = new SolidColorBrush(Color.FromArgb(48, 255, 255, 255)),
                    Child = new TextBlock { Text = plan ?? "⚡ Set a plan", FontFamily = Theme.Text, FontSize = 13, Foreground = Brushes.White }
                };
                chip.MouseLeftButtonUp += (s, e) => { e.Handled = true; GlassMenu.Show(PlanRows(g), MousePoint(), false, true); };
                row.Children.Add(chip);
            }
            text.Children.Add(row);
            root.Children.Add(text);
            root.MouseRightButtonUp += (s, e) => { e.Handled = true; Menu(g, GameLib.Keys("games_fav").Contains(g.Key), GameLib.Keys("games_hidden").Contains(g.Key)); };
            return root;
        }

        // The cover lifts a little and swells on hover, with a soft shadow and a round play button (only a transform and fades: nothing is laid out again)
        FrameworkElement Card(Game g, bool isFav, bool isHidden, bool hasPlan)
        {
            var art = new Grid { Width = CoverW, Height = CoverH, ClipToBounds = true };
            art.Clip = new RectangleGeometry(new Rect(0, 0, CoverW, CoverH), 10, 10);
            if (g.Cover != null && File.Exists(g.Cover))
            {
                // Decoded on a worker thread (a frozen picture, 2x the tile), set when the window shows it: opening never stalls
                var img = new Image { Stretch = Stretch.UniformToFill };
                art.Children.Add(img);
                string cover = g.Cover;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    ImageSource src = Load(cover, 300);
                    Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { if (img.IsLoaded) img.Source = src; })); // (not a card that was dropped meanwhile)
                });
            }
            else
            {
                // No cover on this PC: the game's own icon on a dark tile
                art.Children.Add(new Border { Background = new LinearGradientBrush(Color.FromRgb(70, 72, 86), Color.FromRgb(34, 35, 44), 90) });
                var icon = new Image { Width = 84, Height = 84 };
                art.Children.Add(icon);
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { if (icon.IsLoaded) icon.Source = Icons.Get(g.Icon, 192); })); // (after the window shows, like the covers)
                art.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(10, 0, 10, 16) });
            }
            var dim = new Border { Opacity = 0, Background = new SolidColorBrush(Color.FromArgb(80, 0, 0, 0)), IsHitTestVisible = false };
            var glyph = Dropdown.Glyph("", 19, Brushes.Black);
            glyph.HorizontalAlignment = HorizontalAlignment.Center; glyph.VerticalAlignment = VerticalAlignment.Center; glyph.Margin = new Thickness(3, 0, 0, 0);
            var play = new Border { Width = 50, Height = 50, CornerRadius = new CornerRadius(25), Opacity = 0, Background = new SolidColorBrush(Color.FromArgb(240, 255, 255, 255)), Child = glyph, ToolTip = "Play", HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            play.MouseLeftButtonUp += (s, e) => { e.Handled = true; HideAnimated(); GameLib.Play(g, false); };
            art.Children.Add(dim);
            art.Children.Add(play);
            if (isFav) art.Children.Add(new Border { HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 7, 7, 0), Child = Dropdown.Glyph("", 15, Gold), IsHitTestVisible = false });
            if (hasPlan) art.Children.Add(new TextBlock { Text = "⚡", FontSize = 14, Foreground = Gold, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(8, 5, 0, 0), IsHitTestVisible = false });
            var halo = new RadialGradientBrush();
            halo.GradientStops.Add(new GradientStop(Color.FromArgb(200, 0, 0, 0), 0));
            halo.GradientStops.Add(new GradientStop(Color.FromArgb(150, 0, 0, 0), 0.7));
            halo.GradientStops.Add(new GradientStop(Color.FromArgb(0, 0, 0, 0), 1));
            var shadow = new Border { Width = CoverW + 44, Height = CoverH + 44, Opacity = 0, IsHitTestVisible = false, RenderTransform = new TranslateTransform(0, 12), Background = halo };
            var lift = new Grid { Width = CoverW, Height = CoverH, RenderTransformOrigin = new Point(0.5, 0.5) };
            lift.Children.Add(shadow);
            lift.Children.Add(art);
            var scale = new ScaleTransform(1, 1);
            var move = new TranslateTransform();
            var both = new TransformGroup();
            both.Children.Add(scale);
            both.Children.Add(move);
            lift.RenderTransform = both;
            var card = new StackPanel { Width = CoverW, Margin = new Thickness(0, 0, 18, 18), Background = Brushes.Transparent, Cursor = Cursors.Hand, Opacity = isHidden ? 0.45 : 1 };
            card.Children.Add(lift);
            card.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(2, 7, 2, 0) });
            string hours = GameLib.Hours(g.Minutes);
            if (hours != null) card.Children.Add(new TextBlock { Text = hours, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, Margin = new Thickness(2, 1, 2, 0) });
            Action<bool> hover = on =>
            {
                Fade(dim, on ? 1 : 0, on ? 140 : 200); Fade(play, on ? 1 : 0, on ? 140 : 200); Fade(shadow, on ? 1 : 0, on ? 160 : 220);
                if (Theme.ReduceMotion) return; // (nothing swells)
                var ease = new QuadraticEase { EasingMode = EasingMode.EaseOut };
                Func<double, DoubleAnimation> to = v => new DoubleAnimation(v, TimeSpan.FromMilliseconds(on ? 160 : 220)) { EasingFunction = ease };
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, to(on ? 1.04 : 1));
                scale.BeginAnimation(ScaleTransform.ScaleYProperty, to(on ? 1.04 : 1));
                move.BeginAnimation(TranslateTransform.YProperty, to(on ? -4 : 0));
            };
            card.MouseEnter += (s, e) => hover(true);
            card.MouseLeave += (s, e) => hover(false);
            art.MouseLeftButtonUp += (s, e) => { HideAnimated(); GameLib.Play(g, false); }; // the cover itself = Play
            card.MouseRightButtonUp += (s, e) => { e.Handled = true; Menu(g, isFav, isHidden); };
            return card;
        }

        static Point MousePoint()
        {
            POINT p;
            Native.GetCursorPos(out p);
            return new Point(p.X / App.SystemDpi, p.Y / App.SystemDpi);
        }

        // The plan a game starts with: a ModePicker power mode (gone back to when the game quits), or no change
        List<GlassMenu.Row> PlanRows(Game g)
        {
            int cur = GameLib.Plan(g.Key);
            var rows = new List<GlassMenu.Row> { new GlassMenu.Row((cur < 0 ? "✓ " : "") + "No change", () => { GameLib.SetPlan(g.Key, -1); Rebuild(); }) };
            foreach (KeyValuePair<string, int> m in StatusMenus.PowerModes())
            {
                int slot = m.Value;
                rows.Add(new GlassMenu.Row((slot == cur ? "✓ " : "") + GameLib.PlanName(slot, ""), () => { GameLib.SetPlan(g.Key, slot); Rebuild(); }));
            }
            return rows;
        }

        void Menu(Game g, bool isFav, bool isHidden)
        {
            var rows = new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Play", () => { HideAnimated(); GameLib.Play(g, false); }),
                new GlassMenu.Row("Play with current settings", () => { HideAnimated(); GameLib.PlayCurrent(g); }),
                new GlassMenu.Row("Play in Gaming mode", () => { HideAnimated(); GameLib.Play(g, true); }),
            };
            if (g.Watchable) rows.Add(new GlassMenu.Row("Plan", PlanRows(g)));
            rows.Add(GlassMenu.Row.Line);
            rows.Add(new GlassMenu.Row(isFav ? "Remove from Favourites" : "Add to Favourites", () => { GameLib.Flip("games_fav", g.Key); Rebuild(); }));
            rows.Add(new GlassMenu.Row("Change artwork…", new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Library cover…", () => OpenArtwork(g, false)),
                new GlassMenu.Row("Hero banner…", () => OpenArtwork(g, true))
            }));
            if (g.TakesOptions) rows.Add(new GlassMenu.Row("Launch options…", () => Edit(g, false)));
            if (g.IsManual) rows.Add(new GlassMenu.Row("Edit…", () => Edit(g, true)));
            rows.Add(new GlassMenu.Row("Details", () => Hold(new GameDetails(g, () => { HideAnimated(); GameLib.Play(g, false); }))));
            if (GameLib.FolderOf(g) != null) rows.Add(new GlassMenu.Row("Open folder", () => { HideAnimated(); Catalog.Open(GameLib.FolderOf(g)); }));
            rows.Add(GlassMenu.Row.Line);
            if (g.IsManual) rows.Add(new GlassMenu.Row("Remove from Games", () => { GameLib.RemoveManual(g.Launch); Rescan(false); })); // (the list entry only: the program and its files stay)
            else rows.Add(new GlassMenu.Row(isHidden ? "Show again" : "Hide from Games", () => { GameLib.Flip("games_hidden", g.Key); Rebuild(); Rescan(false); }));
            GlassMenu.Show(rows, MousePoint(), false, true);
        }

        void OpenArtwork(Game game, bool hero)
        {
            Hold(new ArtworkPicker(game, hero, () => Rescan(false, true)));
        }

        void SortMenu()
        {
            string sort = Settings.Get("games_sort", "recent");
            Func<string, string, GlassMenu.Row> by = (key, text) => new GlassMenu.Row((sort == key ? "✓ " : "") + text, () => { Settings.Set("games_sort", key); Rebuild(); });
            GlassMenu.Show(new List<GlassMenu.Row> { by("recent", "Recently played"), by("name", "Name"), by("played", "Hours played") }, MousePoint(), false, true);
        }

        void Options()
        {
            bool showHidden = Settings.On("games_showhidden", false);
            List<string> folders = Settings.Get("games_folders", "").Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries).ToList();
            var rows = new List<GlassMenu.Row>
            {
                new GlassMenu.Row((showHidden ? "✓ " : "") + "Show hidden games", () => { Settings.Set("games_showhidden", showHidden ? "0" : "1"); Rebuild(); }),
                GlassMenu.Row.Line,
                new GlassMenu.Row("Rescan all games", () => Rescan(true)),
                new GlassMenu.Row((GameLib.HasCoverKey ? "✓ " : "") + "Cover art key (SteamGridDB)…", () => { dialog = true; Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, new Action(AskKey)); }),
                new GlassMenu.Row("Search another folder for games…", () => { dialog = true; Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, new Action(PickFolder)); }), // (after the menu has closed)
            };
            // Downloads, Desktop, Documents\Games, <drive>\Games and itch.io's folder are always searched; these are the ones added here
            if (GameLib.HasCoverKey) rows.Add(new GlassMenu.Row("Remove the cover art key", () => GameLib.SaveCoverKey("")));
            if (folders.Count > 0) rows.Add(new GlassMenu.Row("Stop searching a folder", folders.Select(f => new GlassMenu.Row(f, () => { GameLib.Flip("games_folders", f); Rescan(true); })).ToList()));
            GlassMenu.Show(rows, MousePoint(), false, true);
        }

        // The owner's own free key from steamgriddb.com (Preferences > API): kept in Windows Credential Manager, never in the settings file or the log
        void AskKey()
        {
            // Its own window, not a TextPrompt: that one closes the moment it loses focus, and getting the key means going to steamgriddb.com in a browser and coming back
            var ask = new KeyBox("SteamGridDB key",
                "Free: steamgriddb.com → Preferences → API. Games with no cover get one from there; only the game's name goes out. The key is kept in Windows Credential Manager, not in Glass's settings.",
                key =>
                {
                    if (!GameLib.SaveCoverKey(key)) { Log.Write("game cover key: Windows refused to keep it"); return "Windows refused to keep the key. It is not saved."; }
                    Rescan(false, true); // (the covers start coming at once)
                    return null;
                });
            ask.Closed += (s, e) => { dialog = false; if (IsVisible && !hiding) { Native.TakeForeground(Handle); Activate(); } };
            ask.Show();
        }

        void PickFolder()
        {
            try
            {
                using (var d = new System.Windows.Forms.FolderBrowserDialog { Description = "Pick a folder that holds games (a developer's builds, itch.io, a Games folder)" })
                    if (d.ShowDialog(new HwndOwner(Handle)) == System.Windows.Forms.DialogResult.OK && !GameLib.Keys("games_folders").Contains(d.SelectedPath))
                    {
                        GameLib.Flip("games_folders", d.SelectedPath);
                        Rescan(true);
                    }
            }
            finally
            {
                dialog = false;
                if (IsVisible && !hiding) { Native.TakeForeground(Handle); Activate(); }
            }
        }

        class HwndOwner : System.Windows.Forms.IWin32Window
        {
            public IntPtr Handle { get; private set; }
            public HwndOwner(IntPtr h) { Handle = h; }
        }

        // g null: a new game; full: program, name and cover too (an added game), otherwise only its launch options
        void Edit(Game g, bool full)
        {
            Hold(new GameEditor(g, full, (path, name, cover, args) =>
            {
                if (full) { GameLib.SaveManual(g != null ? g.Launch : null, path, name, cover, args); Rescan(false); }
                else GameLib.SetArgs(g.Key, args);
            }));
        }

        // A box of ours over the Games window: this window stays while it's open and gets the focus back when it closes
        void Hold(Window w)
        {
            if (editor != null) { editor.Activate(); return; }
            editor = w;
            w.Closed += (s, e) =>
            {
                editor = null;
                if (IsVisible && !hiding) { Native.TakeForeground(Handle); Activate(); }
            };
            w.Show();
        }

        static FrameworkElement Pill(string glyph, string text, Action run)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(Dropdown.Glyph(glyph, 12, Theme.Primary));
            row.Children.Add(new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, Margin = new Thickness(6, 0, 0, 1) });
            Border b = Theme.Hover(new Border { CornerRadius = new CornerRadius(15), Padding = new Thickness(12, 5, 13, 6), Margin = new Thickness(8, 0, 0, 0), Child = row, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center }, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => run();
            return b;
        }

        // Decoded at px wide (a worker thread: the picture comes back frozen)
        static ImageSource Load(string path, int px)
        {
            if (path == null || !File.Exists(path)) return null;
            try
            {
                var b = new BitmapImage();
                b.BeginInit();
                b.UriSource = new Uri(path);
                b.CreateOptions = BitmapCreateOptions.IgnoreImageCache;
                b.DecodePixelWidth = px;
                b.CacheOption = BitmapCacheOption.OnLoad;
                b.EndInit();
                b.Freeze();
                return b;
            }
            catch { return null; }
        }
    }

    // The game's details: store, play time, last played, plan, folder
    public class GameDetails : GlassWindow
    {
        public GameDetails(Game g, Action play)
        {
            Topmost = true;
            GlassWidth = 460;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(24, 20, 24, 20) };
            col.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Display, FontSize = 20, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 10) });
            string store = g.Key.StartsWith("steam:") ? "Steam" : g.Key.StartsWith("epic:") ? "Epic Games" : g.Key.StartsWith("xbox:") ? "Xbox" : g.IsFound ? "Found in a folder" : "Added by hand";
            Line(col, "From", store);
            Line(col, "Played", g.Minutes > 0 ? GameLib.Duration(g.Minutes) + " in total" : "no time counted yet");
            Line(col, "This week", g.WeekMinutes > 0 ? GameLib.Duration(g.WeekMinutes) : "—");
            Line(col, "Last played", g.Last.Year > 2000 ? g.Last.ToString("d MMM yyyy") + " (" + GameLib.Ago(g.Last, DateTime.Now) + ")" : "never from here");
            Line(col, "Plan", GameLib.PlanText(GameLib.Plan(g.Key)) ?? (g.Watchable ? "no change" : "not available for this game"));
            string args = GameLib.Args(g.Key);
            if (args != "") Line(col, "Launch options", args);
            string folder = GameLib.FolderOf(g);
            if (folder != null) Line(col, "Folder", folder);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 18, 0, 0) };
            buttons.Children.Add(GameEditor.Btn("Close", false, Close));
            if (folder != null) buttons.Children.Add(GameEditor.Btn("Open folder", false, () => Catalog.Open(folder)));
            buttons.Children.Add(GameEditor.Btn("Play", true, () => { Close(); play(); }));
            col.Children.Add(buttons);
            Root.Children.Add(col);
            Loaded += (s, e) => { Native.TakeForeground(Handle); Activate(); SpringIn(0.95); };
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { Close(); e.Handled = true; } };
        }

        static void Line(Panel into, string label, string value)
        {
            var row = new DockPanel { Margin = new Thickness(0, 3, 0, 3) };
            row.Children.Add(new TextBlock { Text = label, Width = 110, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Top });
            row.Children.Add(new TextBlock { Text = value, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap });
            into.Children.Add(row);
        }
    }

    // A small glass box to add a game (program, shortcut or link; name; cover) or to edit one's launch options
    public class GameEditor : GlassWindow
    {
        readonly TextBox path = Field(), name = Field(), cover = Field(), args = Field();
        readonly TextBlock error = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = new SolidColorBrush(Color.FromRgb(255, 105, 97)), Margin = new Thickness(0, 10, 0, 0), TextWrapping = TextWrapping.Wrap, Visibility = Visibility.Collapsed };
        readonly bool full;
        readonly Action<string, string, string, string> save;
        string auto = ""; // the name filled in from the program's file name: replaced while the owner hasn't typed their own

        static TextBox Field()
        {
            return new TextBox { FontFamily = Theme.Text, FontSize = 14, Foreground = Theme.Primary, CaretBrush = Theme.Primary, Background = Theme.Fill, BorderBrush = Theme.Faint, Padding = new Thickness(8, 5, 8, 6) };
        }

        static FrameworkElement Label(string text) { return new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 12, 0, 4) }; }

        public GameEditor(Game g, bool full, Action<string, string, string, string> save)
        {
            this.full = full;
            this.save = save;
            Topmost = true;
            GlassWidth = 470;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(22, 18, 22, 20) };
            col.Children.Add(new TextBlock { Text = g == null ? "Add a game" : full ? "Edit game" : "Launch options", FontFamily = Theme.Text, FontSize = 16, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary });
            if (full)
            {
                col.Children.Add(Label("Program, shortcut or link"));
                col.Children.Add(WithBrowse(path, "Programs and shortcuts|*.exe;*.lnk;*.url|All files|*.*"));
                col.Children.Add(Label("Name"));
                col.Children.Add(name);
                col.Children.Add(Label("Cover picture (optional)"));
                col.Children.Add(WithBrowse(cover, "Pictures|*.jpg;*.jpeg;*.png;*.bmp|All files|*.*"));
            }
            col.Children.Add(Label(full && g == null ? "Launch options (optional), for example -windowed" : "Launch options, for example -windowed (empty: none)"));
            col.Children.Add(args);
            col.Children.Add(error);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 16, 0, 0) };
            buttons.Children.Add(Btn("Cancel", false, Close));
            buttons.Children.Add(Btn("Save", true, Done));
            col.Children.Add(buttons);
            Root.Children.Add(col);
            if (g != null)
            {
                path.Text = g.Launch; name.Text = g.Name; cover.Text = g.Cover ?? "";
                args.Text = GameLib.Args(g.Key);
            }
            path.TextChanged += (s, e) =>
            {
                string guess = GameLib.GuessName(path.Text.Trim().Trim('"'));
                if (name.Text == "" || name.Text == auto) name.Text = guess;
                auto = guess;
            };
            Loaded += (s, e) =>
            {
                Native.TakeForeground(Handle);
                Activate();
                Keyboard.Focus(full ? (g == null ? path : name) : args);
                SpringIn(0.95);
            };
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) { Close(); e.Handled = true; }
                else if (e.Key == Key.Enter) { Done(); e.Handled = true; }
            };
        }

        FrameworkElement WithBrowse(TextBox box, string filter)
        {
            var row = new DockPanel();
            FrameworkElement b = Btn("Browse…", false, () =>
            {
                var dlg = new OpenFileDialog { Filter = filter, DereferenceLinks = false }; // (a shortcut stays the shortcut, with its own options)
                if (dlg.ShowDialog(this) == true) box.Text = dlg.FileName;
            });
            b.Margin = new Thickness(8, 0, 0, 0);
            DockPanel.SetDock(b, System.Windows.Controls.Dock.Right);
            row.Children.Add(b);
            row.Children.Add(box);
            return row;
        }

        internal static Border Btn(string text, bool primary, Action run)
        {
            var b = new Border
            {
                CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 5, 14, 6), Margin = new Thickness(primary ? 8 : 0, 0, 0, 0), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center,
                Child = new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 13, FontWeight = primary ? FontWeights.SemiBold : FontWeights.Normal, Foreground = primary ? Brushes.Black : Theme.Primary }
            };
            if (primary) b.Background = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255)); else Theme.Hover(b, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => run();
            return b;
        }

        void Fail(string text) { error.Text = text; error.Visibility = Visibility.Visible; }

        void Done()
        {
            string p = path.Text.Trim().Trim('"'), c = cover.Text.Trim().Trim('"');
            if (full)
            {
                if (p == "") { Fail("Pick a program, shortcut or link first."); return; }
                if (!GameLib.IsUrl(p) && !File.Exists(p)) { Fail("That file can't be found."); return; }
                if (c != "" && !File.Exists(c)) { Fail("That cover picture can't be found."); return; }
            }
            if (full && args.Text.Trim() != "" && (GameLib.IsUrl(p) || !p.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))) { Fail("Launch options work only for a program (.exe)."); return; }
            string n = name.Text.Trim();
            if (full && n == "") n = GameLib.GuessName(p);
            save(p, n, c, args.Text.Trim());
            Close();
        }
    }
    // "Add X to Games?" after a game that no library knew was played: Add, Not now (asked again another day) or Never (this program is not asked about again).
    // Closing it any other way is Not now. done gets "add", "later" or "never", once
    public class AddOffer : GlassWindow
    {
        readonly Action<string> done;
        internal bool Done;

        public AddOffer(string name, int minutes, Action<string> done)
        {
            this.done = done;
            Topmost = true;
            GlassWidth = 400;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            col.Children.Add(new TextBlock { Text = "Add " + name + " to Games?", FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap });
            col.Children.Add(new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 8, 0, 0), TextWrapping = TextWrapping.Wrap, Text = "You just played it for about " + minutes + " minutes. Added, it shows in Games with its play time, and Glass treats it as a game (fullscreen rules, game mode)." });
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            buttons.Children.Add(KeyBox.Btn("Never", false, () => Pick("never")));
            buttons.Children.Add(KeyBox.Btn("Not now", false, () => Pick("later")));
            buttons.Children.Add(KeyBox.Btn("Add", true, () => Pick("add")));
            col.Children.Add(buttons);
            Root.Children.Add(col);
            Loaded += (s, e) => { Activate(); SpringIn(0.95); };
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Pick("later"); }
                else if (e.Key == Key.Enter) { e.Handled = true; Pick("add"); }
            };
            Closed += (s, e) => { if (!Done) { Done = true; done("later"); } };
        }

        internal void Pick(string what) { if (Done) return; Done = true; done(what); Close(); }

        public static bool Check()
        {
            bool ok = false;
            Action body = () =>
            {
                try
                {
                    string got = null; int n = 0;
                    var a = new AddOffer("g", 12, p => { got = p; n++; });
                    a.Pick("add"); a.Pick("never"); // (the second is ignored)
                    var b = new AddOffer("g", 12, p => { got = p; n++; });
                    b.Pick("never");
                    ok = a.Done && n == 2 && got == "never";
                }
                catch (Exception e) { Log.Write("add offer check: " + e.GetType().Name); }
            };
            if (Thread.CurrentThread.GetApartmentState() == ApartmentState.STA) { body(); return ok; }
            var t = new Thread(() => body());
            t.SetApartmentState(ApartmentState.STA);
            t.Start();
            t.Join(10000);
            return ok;
        }
    }
    // A box for one secret line (the SteamGridDB key): takes the keyboard and stays until Save (or Enter) or Cancel (or Esc). Nothing closes it when the focus moves,
    // because getting the key means a trip to a browser. save returns null when it kept the key, else a message that is shown and the box stays
    public class KeyBox : GlassWindow
    {
        readonly TextBox box = new TextBox();
        readonly TextBlock note = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Brushes.IndianRed, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 0), Visibility = Visibility.Collapsed };
        readonly Func<string, string> save;
        internal bool Done;

        public KeyBox(string title, string hint, Func<string, string> save)
        {
            this.save = save;
            Topmost = true;
            GlassWidth = 400;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            var col = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            col.Children.Add(new TextBlock { Text = title, FontFamily = Theme.Text, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, Margin = new Thickness(0, 0, 0, 10) });
            box.FontFamily = Theme.Text; box.FontSize = 15; box.Foreground = Theme.Primary; box.CaretBrush = Theme.Primary;
            box.Background = Theme.Fill; box.BorderBrush = Theme.Faint; box.Padding = new Thickness(8, 5, 8, 6);
            box.TextChanged += (s, e) => note.Visibility = Visibility.Collapsed;
            col.Children.Add(box);
            col.Children.Add(new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 8, 0, 0), TextWrapping = TextWrapping.Wrap, Text = hint });
            col.Children.Add(note);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            buttons.Children.Add(Btn("Cancel", false, Cancel));
            buttons.Children.Add(Btn("Save", true, Submit));
            col.Children.Add(buttons);
            Root.Children.Add(col);
            Loaded += (s, e) =>
            {
                Native.TakeForeground(Handle); // Alt tap: a click on a widget (or a menu closing) doesn't make Glass the front app
                Activate();
                Keyboard.Focus(box);
                SpringIn(0.95);
                int tries = 0; // (the menu that opened this hands the focus back as it closes: asked again a few times until it sticks)
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };
                t.Tick += (s2, e2) => { if (Done || IsActive || ++tries > 4) { t.Stop(); return; } Native.TakeForeground(Handle); Activate(); Keyboard.Focus(box); };
                t.Start();
            };
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Cancel(); }
                else if (e.Key == Key.Enter) { e.Handled = true; Submit(); }
            };
        }

        internal static Border Btn(string text, bool primary, Action click)
        {
            var b = new Border
            {
                CornerRadius = new CornerRadius(10), Padding = new Thickness(16, 5, 16, 6), Margin = new Thickness(8, 0, 0, 0), Cursor = Cursors.Hand,
                Background = primary ? Theme.Accent : Theme.Fill,
                Child = new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = primary ? Brushes.White : Theme.Primary }
            };
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
            return b;
        }

        internal string Text { get { return box.Text; } set { box.Text = value; } }

        internal void Cancel() { if (Done) return; Done = true; Close(); }

        // Save: nothing typed does nothing (the box stays); a key Windows wouldn't keep shows why and stays
        internal void Submit()
        {
            if (Done) return;
            string key = box.Text.Trim();
            if (key.Length == 0) return;
            string err = save(key);
            if (err != null) { note.Text = err; note.Visibility = Visibility.Visible; return; }
            Done = true;
            Close();
        }

        // Headless (no window is shown): losing the focus must not close it; Save and Cancel do
        // On the calling thread when it is a UI (STA) thread: Theme's brushes belong to the UI thread. Only a bare MTA harness gets its own thread
        public static bool Check()
        {
            bool ok = false;
            Action body = () =>
            {
                try
                {
                    string kept = null; bool refuse = false;
                    var a = new KeyBox("t", "h", k => { if (refuse) return "no"; kept = k; return null; });
                    a.OnDeactivated(EventArgs.Empty); // (what moving to a browser does)
                    bool survived = !a.Done;
                    a.Submit(); // (nothing typed)
                    bool emptyStays = !a.Done && kept == null;
                    refuse = true; a.Text = "  k1  "; a.Submit();
                    bool refusedStays = !a.Done && kept == null && a.note.Visibility == Visibility.Visible;
                    refuse = false; a.Submit();
                    bool saved = a.Done && kept == "k1"; // (trimmed)
                    string kept2 = null;
                    var b = new KeyBox("t", "h", k => { kept2 = k; return null; });
                    b.Text = "x"; b.OnDeactivated(EventArgs.Empty); b.Cancel();
                    ok = survived && emptyStays && refusedStays && saved && b.Done && kept2 == null;
                }
                catch (Exception e) { Log.Write("key box check: " + e.GetType().Name); }
            };
            if (Thread.CurrentThread.GetApartmentState() == ApartmentState.STA) { body(); return ok; }
            var t = new Thread(() => body());
            t.SetApartmentState(ApartmentState.STA);
            t.Start();
            t.Join(10000);
            return ok;
        }
    }
}
