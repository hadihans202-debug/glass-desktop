// Games (dock button): installed Steam (every Steam library), Epic and Xbox games with their covers, plus games added
// by hand (a program, shortcut or link, a name, optional cover). Play starts it; "Gaming" first asks ModePicker for
// Gaming mode (only on that click), waits until G-Helper has switched, then starts it. Games also show in Spotlight.
// Header: close (red dot), Add game, Options (sort, show hidden, rescan). Right-click a game: favourite, launch options,
// edit, show in folder, hide (stores' and found games) or remove (added ones). Loose games (a developer's build, a zip,
// itch.io) are found by folder: Downloads, Desktop, Documents\Games, <drive>\Games, itch's apps folder and any folder added
// in Options. Everything chosen is kept in glass-settings.txt:
// games_manual, games_args, games_fav, games_hidden, games_showhidden, games_sort, games_folders.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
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
            lock (scanLock) { return ScanAll(fresh); }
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
            // A hidden game (Steam's Blender, say) no longer counts as a game in front: no folder, so it holds no banners or hotkeys. A copy: the found list is cached
            HashSet<string> hidden = Keys("games_hidden");
            if (hidden.Count > 0)
                list = list.Select(g => !hidden.Contains(g.Key) || g.Folder == null ? g : new Game { Key = g.Key, Name = g.Name, Cover = g.Cover, Icon = g.Icon, Launch = g.Launch, Minutes = g.Minutes, Last = g.Last }).ToList();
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
            string d = dir.TrimEnd('\\'), win = Environment.GetFolderPath(Environment.SpecialFolder.Windows).TrimEnd('\\');
            return Path.GetPathRoot(dir) == dir || d.Equals(win, StringComparison.OrdinalIgnoreCase) || d.StartsWith(win + "\\", StringComparison.OrdinalIgnoreCase)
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
            return (ok ? "PASS" : "FAIL") + " games: saved entries round-trip, sort orders, launch link, Epic manifests (binary and JSON), too-wide folders, options only for programs, loose games found by their engine files";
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
            return minutes < 60 ? minutes + " min played" : (minutes / 60) + " h played";
        }
    }

    // ---------------------------------------------------------------- the Games window

    public class GamesWindow : GlassWindow
    {
        static GamesWindow current;
        static readonly Brush Red = Frozen(Color.FromRgb(255, 95, 87)), Gold = Frozen(Color.FromRgb(255, 204, 0));
        readonly StackPanel body = new StackPanel();
        readonly TextBlock count;
        bool hiding;
        GameEditor editor; // the add / edit box while it's open: clicking into it must not hide this window
        bool dialog;       // the folder picker is open: same
        const double CoverW = 150, CoverH = 225;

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
            double w = Math.Min(1060, SystemParameters.PrimaryScreenWidth - 120), h = Math.Min(700, SystemParameters.PrimaryScreenHeight - 180);
            GlassWidth = w;
            Height = h + 2 * Shadow;
            Root.Height = h;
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
            col.Children.Add(Theme.Rubber(new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly }));
            Root.Children.Add(col);
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape && editor == null) { HideAnimated(); e.Handled = true; } };
            Deactivated += (s, e) => { if (editor == null && !dialog) AppMenu.OnDeactivated(this, HideAnimated, () => hiding); }; // (its right-click menu takes the focus; so does the editor)
        }

        void Open()
        {
            hiding = false;
            Left = (SystemParameters.PrimaryScreenWidth - Width) / 2;
            Top = (SystemParameters.PrimaryScreenHeight - Height) / 2;
            Build(GameLib.All); // what was found last time, at once; a fresh scan follows
            Show();
            Native.TakeForeground(Handle);
            Activate();
            SpringIn(0.95);
            Rescan(false);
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
        void Rescan(bool force)
        {
            if (force) built = null;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                GameLib.Scan(force);
                Dispatcher.BeginInvoke(new Action(() => { if (IsVisible) Build(GameLib.All); })); // (the newest scan's list, whichever finished last)
            });
        }

        void Rebuild() { built = null; Build(GameLib.All); }

        string built; // what the grid shows, so a fresh scan only rebuilds when something changed

        void Build(List<Game> games)
        {
            HashSet<string> fav = GameLib.Keys("games_fav"), hide = GameLib.Keys("games_hidden");
            bool showHidden = Settings.On("games_showhidden", false);
            string sort = Settings.Get("games_sort", "recent");
            List<Game> shown = GameLib.Sorted(games.Where(g => showHidden || !hide.Contains(g.Key)), sort);
            string sig = sort + showHidden + string.Join("|", fav) + "#" + string.Join("|", shown.Select(x => x.Key + x.Minutes + x.Name + x.Cover + hide.Contains(x.Key)));
            if (sig == built && body.Children.Count > 0) return;
            built = sig;
            body.Children.Clear();
            int hidden = games.Count(g => hide.Contains(g.Key));
            count.Text = shown.Count == 0 ? "No games yet: Add game, or install one" : shown.Count + (shown.Count == 1 ? " game" : " games") + (hidden > 0 && !showHidden ? ", " + hidden + " hidden" : "");
            List<Game> favs = shown.Where(g => fav.Contains(g.Key)).ToList(), rest = shown.Where(g => !fav.Contains(g.Key)).ToList();
            if (favs.Count > 0)
            {
                body.Children.Add(Label("Favourites"));
                body.Children.Add(Wrap(favs, fav, hide));
                if (rest.Count > 0) body.Children.Add(Label("All games"));
            }
            if (rest.Count > 0) body.Children.Add(Wrap(rest, fav, hide));
        }

        static FrameworkElement Label(string text) { return new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Secondary, Margin = new Thickness(2, 0, 0, 10) }; }

        FrameworkElement Wrap(List<Game> games, HashSet<string> fav, HashSet<string> hide)
        {
            var wrap = new WrapPanel();
            foreach (Game g in games) wrap.Children.Add(Card(g, fav.Contains(g.Key), hide.Contains(g.Key)));
            return wrap;
        }

        FrameworkElement Card(Game g, bool isFav, bool isHidden)
        {
            var art = new Grid { Width = CoverW, Height = CoverH, ClipToBounds = true };
            art.Clip = new RectangleGeometry(new Rect(0, 0, CoverW, CoverH), 10, 10);
            if (g.Cover != null && File.Exists(g.Cover))
            {
                // Decoded just after the window shows (like the Apps grid's icons), so opening never stalls
                var img = new Image { Stretch = Stretch.UniformToFill };
                art.Children.Add(img);
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { if (img.IsLoaded) img.Source = Load(g.Cover); })); // (not a card that was dropped meanwhile)
            }
            else
            {
                // No cover on this PC (Epic, Xbox, an added game): the game's own icon on a dark tile
                art.Children.Add(new Border { Background = new LinearGradientBrush(Color.FromRgb(70, 72, 86), Color.FromRgb(34, 35, 44), 90) });
                var icon = new Image { Width = 84, Height = 84 };
                art.Children.Add(icon);
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { if (icon.IsLoaded) icon.Source = Icons.Get(g.Icon, 192); })); // (after the window shows, like the covers)
                art.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(10, 0, 10, 16) });
            }
            // On hover: Play and Gaming buttons over the bottom of the cover
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 10), Opacity = 0 };
            buttons.Children.Add(Button("", "Play", "Play", () => { HideAnimated(); GameLib.Play(g, false); }));
            buttons.Children.Add(Button("", "Gaming", "Switch to Gaming mode, then play", () => { HideAnimated(); GameLib.Play(g, true); }));
            var shade = new Border { Height = 70, VerticalAlignment = VerticalAlignment.Bottom, Opacity = 0, Background = new LinearGradientBrush(Color.FromArgb(0, 0, 0, 0), Color.FromArgb(170, 0, 0, 0), 90) };
            art.Children.Add(shade);
            art.Children.Add(buttons);
            if (isFav) art.Children.Add(new Border { HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 7, 7, 0), Child = Dropdown.Glyph("", 15, Gold), IsHitTestVisible = false });
            var card = new StackPanel { Width = CoverW, Margin = new Thickness(0, 0, 18, 18), Background = Brushes.Transparent, Cursor = Cursors.Hand, Opacity = isHidden ? 0.45 : 1 };
            card.Children.Add(art);
            card.Children.Add(new TextBlock { Text = g.Name, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(2, 7, 2, 0) });
            string hours = GameLib.Hours(g.Minutes);
            if (hours != null) card.Children.Add(new TextBlock { Text = hours, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, Margin = new Thickness(2, 1, 2, 0) });
            card.MouseEnter += (s, e) => { Fade(buttons, 1, 140); Fade(shade, 1, 140); };
            card.MouseLeave += (s, e) => { Fade(buttons, 0, 200); Fade(shade, 0, 200); };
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

        void Menu(Game g, bool isFav, bool isHidden)
        {
            var rows = new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Play", () => { HideAnimated(); GameLib.Play(g, false); }),
                new GlassMenu.Row("Play in Gaming mode", () => { HideAnimated(); GameLib.Play(g, true); }),
                GlassMenu.Row.Line,
                new GlassMenu.Row(isFav ? "Remove from Favourites" : "Add to Favourites", () => { GameLib.Flip("games_fav", g.Key); Rebuild(); }),
            };
            if (g.TakesOptions) rows.Add(new GlassMenu.Row("Launch options…", () => Edit(g, false)));
            if (g.IsManual) rows.Add(new GlassMenu.Row("Edit…", () => Edit(g, true)));
            if (!string.IsNullOrEmpty(g.Folder) && Directory.Exists(g.Folder)) rows.Add(new GlassMenu.Row("Show in folder", () => { HideAnimated(); Catalog.Open(g.Folder); }));
            rows.Add(GlassMenu.Row.Line);
            if (g.IsManual) rows.Add(new GlassMenu.Row("Remove from Games", () => { GameLib.RemoveManual(g.Launch); Rescan(false); })); // (the list entry only: the program and its files stay)
            else rows.Add(new GlassMenu.Row(isHidden ? "Show again" : "Hide from Games", () => { GameLib.Flip("games_hidden", g.Key); Rebuild(); Rescan(false); }));
            GlassMenu.Show(rows, MousePoint(), false, true);
        }

        void Options()
        {
            string sort = Settings.Get("games_sort", "recent");
            bool showHidden = Settings.On("games_showhidden", false);
            List<string> folders = Settings.Get("games_folders", "").Split(new[] { '|' }, StringSplitOptions.RemoveEmptyEntries).ToList();
            Func<string, string, GlassMenu.Row> by = (key, text) => new GlassMenu.Row((sort == key ? "✓ " : "") + text, () => { Settings.Set("games_sort", key); Rebuild(); });
            var rows = new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Sort by", new List<GlassMenu.Row> { by("recent", "Recently played"), by("name", "Name"), by("played", "Most played") }),
                new GlassMenu.Row((showHidden ? "✓ " : "") + "Show hidden games", () => { Settings.Set("games_showhidden", showHidden ? "0" : "1"); Rebuild(); }),
                GlassMenu.Row.Line,
                new GlassMenu.Row("Rescan all games", () => Rescan(true)),
                new GlassMenu.Row("Search another folder for games…", () => { dialog = true; Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, new Action(PickFolder)); }), // (after the menu has closed)
            };
            // Downloads, Desktop, Documents\Games, <drive>\Games and itch.io's folder are always searched; these are the ones added here
            if (folders.Count > 0) rows.Add(new GlassMenu.Row("Stop searching a folder", folders.Select(f => new GlassMenu.Row(f, () => { GameLib.Flip("games_folders", f); Rescan(true); })).ToList()));
            GlassMenu.Show(rows, MousePoint(), false, true);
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
            if (editor != null) { editor.Activate(); return; }
            editor = new GameEditor(g, full, (path, name, cover, args) =>
            {
                if (full) { GameLib.SaveManual(g != null ? g.Launch : null, path, name, cover, args); Rescan(false); }
                else GameLib.SetArgs(g.Key, args);
            });
            editor.Closed += (s, e) =>
            {
                editor = null;
                if (IsVisible && !hiding) { Native.TakeForeground(Handle); Activate(); }
            };
            editor.Show();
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

        static Border Btn(string text, bool primary, Action run)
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
}
