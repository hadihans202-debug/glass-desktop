// Downloads in progress, for the Now Bar's "download" activity: browser files in Downloads (Chrome/Edge .crdownload,
// Firefox .part), Free Download Manager (its own database, torrents too), Steam, the Microsoft Store / Xbox app, Epic.
// Battery: nothing is read fast unless something downloads. Partial files are noticed by a FileSystemWatcher (names
// only, so a growing file raises no events); the rest is looked at every 12 s (FDM every 15 s, only while it runs).
// While anything is in progress everything is read every 2 s. All of it on a background timer, never the UI thread.
// Privacy: names and paths only ever reach the UI, never the log.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Threading;
using Microsoft.Win32;
using Windows.ApplicationModel.Store.Preview.InstallControl;

namespace Glass
{
    public static class Downloads
    {
        public class Item
        {
            public string Key, Name, Source, Path; // Path: the finished file or folder (browsers, FDM): Open, Show in Folder
            public long Done, Total;                // bytes (Total 0: unknown)
            public int Percent = -1;                // when only a percentage is known (Store)
            public double Speed;                    // bytes a second (0: unknown)
            public bool Finished;
            internal DateTime Alive, Moved, Ended, Born = DateTime.UtcNow; // last sign of life; last growth; when it finished
            internal DateTime Stamp;                // a partial file's last write / a Steam manifest's
            internal string Staging;                // Epic: the folder that exists while it installs
            internal bool Seen;                     // Epic: that folder showed up
            public double Frac { get { return Total > 0 ? Math.Min(1, Done / (double)Total) : Percent >= 0 ? Percent / 100.0 : -1; } }
            public TimeSpan? Left { get { return Total > 0 && Speed > 0 && !Finished ? TimeSpan.FromSeconds((Total - Done) / Speed) : (TimeSpan?)null; } }
            internal Item Copy() { return (Item)MemberwiseClone(); }
        }

        public static List<Item> List = new List<Item>(); // what to show (UI thread): finished ones first, then the biggest
        public static event Action Changed;               // raised on the UI thread

        static readonly Dictionary<string, Item> items = new Dictionary<string, Item>(StringComparer.OrdinalIgnoreCase); // (locked)
        static readonly List<FileSystemWatcher> watchers = new List<FileSystemWatcher>();
        static Timer timer;
        static Dispatcher ui;
        static int busy;
        static bool fast;
        static string lastSig = "";
        const int Fast = 2000, Slow = 12000;
        static readonly TimeSpan Stall = TimeSpan.FromSeconds(30), KeepDone = TimeSpan.FromSeconds(8);

        public static void Start()
        {
            if (timer != null) return;
            ui = Dispatcher.CurrentDispatcher;
            timer = new Timer(_ => Poll());
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try { Setup(); } catch (Exception e) { Log.Write("downloads setup: " + e.GetType().Name); }
                timer.Change(0, Timeout.Infinite);
            });
        }

        static void Setup()
        {
            string dl = Native.KnownFolder(new Guid("374DE290-123F-4565-9164-39C4925E467B")) ?? System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads"); // FOLDERID_Downloads (it can be moved)
            if (Directory.Exists(dl))
            {
                var w = new FileSystemWatcher(dl) { IncludeSubdirectories = true, NotifyFilter = NotifyFilters.FileName };
                w.Created += (s, e) => { if (Partial(e.FullPath)) { lock (items) if (!items.ContainsKey("file:" + e.FullPath)) items["file:" + e.FullPath] = NewFile(e.FullPath); Soon(); } };
                w.Renamed += (s, e) => Renamed(e.OldFullPath, e.FullPath);
                w.EnableRaisingEvents = true;
                watchers.Add(w);
                // Already downloading when Glass started: partial files written in the last minute (top level only)
                DateTime recent = DateTime.UtcNow.AddMinutes(-1);
                foreach (string f in Directory.EnumerateFiles(dl).Where(Partial))
                    if (File.GetLastWriteTimeUtc(f) > recent) lock (items) items["file:" + f] = NewFile(f);
            }
            steamApps = SteamLibraries();
            if (File.Exists(EpicLog)) epicAt = Math.Max(0, new FileInfo(EpicLog).Length - 256 * 1024); // (an install already running)
        }

        // A watcher event while idle: look now instead of in up to 12 s
        static void Soon() { if (!fast && timer != null) timer.Change(300, Timeout.Infinite); }

        static void Poll()
        {
            if (Interlocked.Exchange(ref busy, 1) == 1) return;
            DateTime now = DateTime.UtcNow;
            try
            {
                Try("files", () => Files(now));
                Try("steam", () => Steam(now));
                Try("store", () => Store(now));
                Try("epic", () => Epic(now));
                Try("fdm", () => Fdm(now));
                Publish(now);
            }
            catch (Exception e) { Log.Write("downloads: " + e.GetType().Name); }
            finally { busy = 0; timer.Change(fast ? Fast : Slow, Timeout.Infinite); }
        }

        // (one failing source doesn't stop the others; logged by type only, as messages can hold file names)
        static readonly HashSet<string> logged = new HashSet<string>();
        static void Try(string what, Action a)
        {
            try { a(); }
            catch (Exception e) { if (logged.Add(what + e.GetType().Name)) Log.Write("downloads " + what + ": " + e.GetType().Name); }
        }

        // The bytes so far: speed (smoothed) from the growth since the last change
        static void Sample(Item i, long done, DateTime now)
        {
            bool first = i.Moved == DateTime.MinValue; // (the first look only sets the baseline)
            if (!first && done > i.Done)
            {
                double dt = (now - i.Moved).TotalSeconds, inst = (done - i.Done) / Math.Max(0.5, dt);
                i.Speed = i.Speed > 0 ? i.Speed * 0.6 + inst * 0.4 : inst;
                i.Alive = now;
            }
            if (first || done != i.Done) { i.Done = done; i.Moved = now; }
            if (now - i.Moved > Stall) i.Speed = 0;
        }

        static void Finish(Item i, string path, DateTime now) { i.Finished = true; i.Path = path; i.Ended = now; i.Speed = 0; if (i.Total > 0) i.Done = i.Total; }

        static void Publish(DateTime now)
        {
            List<Item> snap;
            lock (items)
            {
                foreach (Item i in items.Values.ToList())
                    if ((i.Finished && now - i.Ended > KeepDone) || (!i.Finished && i.Key.StartsWith("file:") && now - i.Alive > TimeSpan.FromMinutes(10)))
                        items.Remove(i.Key); // done and shown; or a partial file nobody is writing (an abandoned download)
                snap = items.Values.Where(i => Visible(i, now)).Select(i => i.Copy())
                    .OrderByDescending(i => i.Finished).ThenByDescending(i => i.Ended).ThenByDescending(i => Math.Max(i.Total, i.Done)).ToList();
            }
            fast = snap.Count > 0;
            string sig = string.Join("|", snap.Select(i => i.Key + i.Done + i.Finished + i.Percent));
            if (sig == lastSig) return;
            lastSig = sig;
            ui.BeginInvoke(new Action(() => { List = snap; if (Changed != null) Changed(); }));
        }

        static bool Visible(Item i, DateTime now)
        {
            if (i.Finished) return true;
            if (i.Key.StartsWith("epic:")) return i.Seen;
            if (i.Key.StartsWith("file:") || i.Key.StartsWith("fdm:")) return now - i.Alive < Stall; // growing (a paused or old one stays quiet)
            return true; // Steam and Store say themselves whether they're downloading
        }

        // ---------------------------------------------------------- browsers: partial files in Downloads

        static readonly string[] PartExt = { ".crdownload", ".part" };
        internal static bool Partial(string path) { return PartExt.Any(x => path.EndsWith(x, StringComparison.OrdinalIgnoreCase)); }
        internal static string Final(string part) { return part.Substring(0, part.LastIndexOf('.')); } // a.zip.crdownload -> a.zip

        static Item NewFile(string part)
        {
            return new Item { Key = "file:" + part, Name = System.IO.Path.GetFileName(Final(part)), Source = part.EndsWith(".part", StringComparison.OrdinalIgnoreCase) ? "Firefox" : "Browser", Alive = DateTime.UtcNow };
        }

        // Chrome/Edge/Firefox finish by renaming the partial file to its real name (Chrome also renames "Unconfirmed 123")
        static void Renamed(string old, string now)
        {
            bool was = Partial(old), isPart = Partial(now);
            if (!was && !isPart) return;
            lock (items)
            {
                Item i;
                if (items.TryGetValue("file:" + old, out i)) items.Remove(i.Key);
                else if (was) i = NewFile(old); // (one that started before Glass, or went quiet)
                if (isPart) { if (i == null) i = NewFile(now); i.Key = "file:" + now; i.Name = System.IO.Path.GetFileName(Final(now)); }
                else
                {
                    i.Key = "file:" + now; i.Name = System.IO.Path.GetFileName(now);
                    try { i.Total = new FileInfo(now).Length; } catch { }
                    Finish(i, now, DateTime.UtcNow);
                }
                items[i.Key] = i;
            }
            Soon();
        }

        static void Files(DateTime now)
        {
            List<Item> files;
            lock (items) files = items.Values.Where(i => !i.Finished && i.Key.StartsWith("file:")).ToList();
            foreach (Item i in files)
            {
                string part = i.Key.Substring(5);
                var fi = new FileInfo(part); // (asks the file system: up to date even while the browser holds it open)
                if (fi.Exists)
                {
                    Sample(i, fi.Length, now);
                    if (fi.LastWriteTimeUtc != i.Stamp) { if (i.Stamp > DateTime.MinValue) i.Alive = now; i.Stamp = fi.LastWriteTimeUtc; }
                    continue;
                }
                // Gone without a rename we saw: finished if the real file is there, else cancelled
                lock (items) { if (File.Exists(Final(part)) && now - i.Alive < Stall) Finish(i, Final(part), now); else items.Remove(i.Key); }
            }
        }

        // ---------------------------------------------------------- Steam: appmanifest_*.acf in every library

        static List<string> steamApps = new List<string>();
        static readonly Dictionary<string, DateTime> acfStamp = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase);

        // Every library's steamapps folder (GameLib.Steam uses it too; libraries added while Glass runs are seen after a restart)
        internal static List<string> SteamLibraries()
        {
            var list = new List<string>();
            string root = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath", null) as string;
            if (root == null) return list;
            root = System.IO.Path.GetFullPath(root);
            list.Add(System.IO.Path.Combine(root, "steamapps"));
            string folders = System.IO.Path.Combine(root, @"steamapps\libraryfolders.vdf"), text = null;
            try { if (File.Exists(folders)) text = File.ReadAllText(folders); }
            catch (Exception e) { Log.Write("steam libraries: " + e.GetType().Name); } // (Steam rewrites it at sign-in: the main library still counts)
            if (text != null)
                foreach (Match m in Regex.Matches(text, "\"path\"\\s+\"(.+?)\""))
                    list.Add(System.IO.Path.Combine(m.Groups[1].Value.Replace(@"\\", @"\"), "steamapps"));
            return list.Distinct(StringComparer.OrdinalIgnoreCase).Where(Directory.Exists).ToList();
        }

        public class Acf { public string Id, Name, Dir; public int Flags; public long Done, Total; } // Dir: installdir (under steamapps\common)

        internal static Acf ParseAcf(string text)
        {
            Func<string, string> f = k => { Match m = Regex.Match(text, "\"" + k + "\"\\s+\"((?:\\\\.|[^\"\\\\])*)\"", RegexOptions.IgnoreCase); return m.Success ? m.Groups[1].Value.Replace("\\\"", "\"") : null; }; // (escaped quotes in names)
            var a = new Acf { Id = f("appid"), Name = f("name"), Dir = f("installdir") };
            int.TryParse(f("StateFlags"), out a.Flags);
            long.TryParse(f("BytesDownloaded"), out a.Done);
            long.TryParse(f("BytesToDownload"), out a.Total);
            return a.Id == null ? null : a;
        }

        // StateFlags: 4 installed, 256 update running, 512 paused, 1024 update started, 1048576 downloading
        internal static bool SteamBusy(int flags) { return (flags & (256 | 1024 | 1048576)) != 0 && (flags & 512) == 0; }

        static void Steam(DateTime now)
        {
            foreach (string dir in steamApps)
            {
                string[] acfs;
                try { acfs = Directory.GetFiles(dir, "appmanifest_*.acf"); }
                catch (Exception) { continue; } // (a library on a drive that's unplugged or gone)
                foreach (string acf in acfs)
                {
                    DateTime t = File.GetLastWriteTimeUtc(acf), was;
                    if (acfStamp.TryGetValue(acf, out was) && was == t) continue; // only manifests Steam rewrote
                    acfStamp[acf] = t;
                    Acf a;
                    try { a = ParseAcf(File.ReadAllText(acf)); } catch (IOException) { acfStamp.Remove(acf); continue; } // (being written: next time)
                    if (a == null) continue;
                    string key = "steam:" + a.Id;
                    lock (items)
                    {
                        Item i;
                        items.TryGetValue(key, out i);
                        if (SteamBusy(a.Flags))
                        {
                            if (i == null) items[key] = i = new Item { Key = key, Source = "Steam" };
                            i.Name = a.Name ?? "Steam game"; i.Total = a.Total; i.Alive = now;
                            Sample(i, a.Done, now);
                        }
                        else if (i != null && !i.Finished)
                        {
                            if ((a.Flags & 4) != 0 && (a.Flags & 2) == 0) Finish(i, null, now); else items.Remove(key); // installed: done; paused or cancelled: away
                        }
                    }
                }
            }
            // A manifest left "updating" when Steam closed would show forever: Steam's downloads need Steam running
            lock (items)
                if (items.Values.Any(i => i.Key.StartsWith("steam:") && !i.Finished) && Process.GetProcessesByName("steam").Length == 0)
                    foreach (Item i in items.Values.Where(i => i.Key.StartsWith("steam:") && !i.Finished).ToList()) items.Remove(i.Key);
        }

        // ---------------------------------------------------------- Microsoft Store / Xbox app

        static AppInstallManager store;
        static bool storeOff;

        static void Store(DateTime now)
        {
            if (storeOff) return;
            try { if (store == null) store = new AppInstallManager(); } // (works unpackaged and elevated; ~100 ms the first time, ~5 ms after)
            catch { storeOff = true; throw; }
            var live = new Dictionary<string, int>();
            foreach (AppInstallItem x in store.AppInstallItems)
            {
                AppInstallStatus s = x.GetCurrentStatus();
                int st = (int)s.InstallState; // 1 Starting, 2 AcquiringLicense, 3 Downloading, 4 RestoringData, 5 Installing, 6 Completed
                string key = "store:" + x.PackageFamilyName;
                live[key] = st;
                if (st < 1 || st > 5) continue; // queued, paused, failed (some sit there for months)
                lock (items)
                {
                    Item i;
                    if (!items.TryGetValue(key, out i)) items[key] = i = new Item { Key = key, Source = "Microsoft Store", Name = StoreName(x.PackageFamilyName) };
                    i.Total = s.DownloadSizeInBytes > 1 ? (long)s.DownloadSizeInBytes : 0; // (1 = not known yet)
                    i.Percent = (int)s.PercentComplete;
                    i.Alive = now;
                    Sample(i, (long)s.BytesDownloaded, now);
                }
            }
            lock (items)
                foreach (Item i in items.Values.Where(i => i.Key.StartsWith("store:") && !i.Finished).ToList())
                {
                    int st;
                    if (live.TryGetValue(i.Key, out st) && st == 6) Finish(i, null, now); // completed
                    else if (!live.ContainsKey(i.Key) || st < 1 || st > 5) items.Remove(i.Key); // (gone from the queue without completing: cancelled, not "Done")
                }
        }

        // Its Start menu name once installed; else from the package name ("5319275A.WhatsAppDesktop" -> WhatsAppDesktop)
        static string StoreName(string family)
        {
            try
            {
                AppEntry a = Catalog.Apps.ToList().FirstOrDefault(e => e.Aumid != null && e.Aumid.StartsWith(family + "!", StringComparison.OrdinalIgnoreCase));
                if (a != null) return a.Name;
            }
            catch { } // (the list was being replaced)
            string n = family.Split('_')[0];
            n = n.Substring(n.LastIndexOf('.') + 1);
            return Regex.IsMatch(n, "^[A-Za-z]{3}") ? n : "Microsoft Store app";
        }

        // ---------------------------------------------------------- Epic: its log names the install; its staging folder lives while it runs

        static readonly string EpicLog = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"EpicGamesLauncher\Saved\Logs\EpicGamesLauncher.log");
        static long epicAt = -1;

        // A game install or update in new log text: {install folder, staging folder}. The launcher's own content
        // (EpicGamesLauncher\Data\EMS, Epic Games\Launcher) updates the same way and is left out. Epic logs no progress.
        internal static List<string[]> EpicStarts(string text)
        {
            var starts = new List<string[]>();
            string dir = null;
            foreach (Match m in Regex.Matches(text, @"Build Config: (InstallDirectory|StagingDirectory): ([^\r\n]+)"))
            {
                string v = m.Groups[2].Value.Trim().Replace('/', '\\');
                if (m.Groups[1].Value == "InstallDirectory")
                    dir = v.Length > 3 && v.IndexOf(@"\EpicGamesLauncher\", StringComparison.OrdinalIgnoreCase) < 0 && !v.TrimEnd('\\').EndsWith(@"Epic Games\Launcher", StringComparison.OrdinalIgnoreCase) ? v : null;
                else if (dir != null && v.Length > 0) { starts.Add(new[] { dir, v }); dir = null; }
            }
            return starts;
        }

        static void Epic(DateTime now)
        {
            if (epicAt >= 0)
            {
                long len = File.Exists(EpicLog) ? new FileInfo(EpicLog).Length : 0;
                if (len < epicAt) epicAt = 0; // a new log (the launcher restarted)
                if (len > epicAt)
                {
                    long from = Math.Max(epicAt, len - 1024 * 1024); // (tail only the new bytes, at most 1 MB)
                    var buf = new byte[len - from];
                    using (var fs = new FileStream(EpicLog, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                    {
                        fs.Position = from;
                        int n = 0, r;
                        while (n < buf.Length && (r = fs.Read(buf, n, buf.Length - n)) > 0) n += r;
                        int end = Array.LastIndexOf(buf, (byte)'\n', Math.Max(0, n - 1));
                        if (end < 0) return; // (no whole line yet)
                        epicAt = from + end + 1;
                        foreach (string[] s in EpicStarts(Encoding.UTF8.GetString(buf, 0, end + 1)))
                            lock (items)
                            {
                                string key = "epic:" + s[0];
                                if (!items.ContainsKey(key) || items[key].Finished) items[key] = new Item { Key = key, Name = System.IO.Path.GetFileName(s[0].TrimEnd('\\')), Source = "Epic Games", Staging = s[1] };
                            }
                    }
                }
            }
            else if (File.Exists(EpicLog)) epicAt = new FileInfo(EpicLog).Length; // (Epic installed since Glass started)
            lock (items)
                foreach (Item i in items.Values.Where(i => i.Key.StartsWith("epic:") && !i.Finished).ToList())
                {
                    if (Directory.Exists(i.Staging)) { i.Seen = true; i.Alive = now; }
                    else if (i.Seen) Finish(i, null, now);
                    else if (now - i.Born > TimeSpan.FromSeconds(90)) items.Remove(i.Key); // never started (or the old log's)
                }
        }

        // ---------------------------------------------------------- Free Download Manager: its database (torrents too)

        // Unfinished rows say which files; progress comes from the files themselves: torrents are pre-sized (sparse),
        // so the bytes really on disk (GetCompressedFileSize) are what's downloaded; a plain download just grows.
        // Only rows whose bytes grew count as downloading (paused and queued ones stay quiet).
        static readonly string FdmDb = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Softdeluxe\Free Download Manager\db.sqlite");
        static DateTime fdmRead;
        static List<FdmRow> fdmRows = new List<FdmRow>();
        class FdmRow { public long Id; public string Name, Folder; public List<FdmFile> Files; }
        public class FdmFile { public string Path, Tmp; public long Size; }

        static void Fdm(DateTime now)
        {
            if (now - fdmRead >= TimeSpan.FromSeconds(15))
            {
                fdmRead = now;
                bool running = File.Exists(FdmDb) && Process.GetProcessesByName("fdm").Length > 0;
                var before = fdmRows;
                fdmRows = running ? FdmQuery() ?? fdmRows : new List<FdmRow>();
                // Rows that left the unfinished list while we showed them: done (deleted ones too; FDM writes its database only every few minutes)
                lock (items)
                    foreach (FdmRow r in before.Where(b => !fdmRows.Any(x => x.Id == b.Id)))
                    {
                        Item i;
                        if (running && items.TryGetValue("fdm:" + r.Id, out i) && !i.Finished && Visible(i, now)) Finish(i, Target(r), now);
                        else items.Remove("fdm:" + r.Id);
                    }
            }
            foreach (FdmRow r in fdmRows)
            {
                long total = 0, done = 0;
                foreach (FdmFile f in r.Files)
                {
                    string tmp = string.IsNullOrEmpty(f.Tmp) ? null : System.IO.Path.Combine(r.Folder, f.Tmp);
                    string full = tmp != null && File.Exists(tmp) ? tmp : System.IO.Path.Combine(r.Folder, f.Path); // (renamed to its real name when done)
                    var fi = new FileInfo(full);
                    long len = fi.Exists ? fi.Length : 0;
                    total += f.Size > 0 ? f.Size : len;
                    if (fi.Exists) done += Math.Min(len, OnDisk(full));
                }
                string key = "fdm:" + r.Id;
                lock (items)
                {
                    Item i;
                    if (!items.TryGetValue(key, out i)) items[key] = i = new Item { Key = key, Name = r.Name, Source = "FDM" };
                    if (i.Finished) continue;
                    i.Total = total;
                    Sample(i, done, now);
                    if (total > 0 && done >= total && Visible(i, now)) Finish(i, Target(r), now); // (all there before the database says so)
                }
            }
        }

        // Open / Show in Folder: the one file, or a torrent's top folder
        static string Target(FdmRow r)
        {
            if (r.Files.Count == 0) return null;
            string p = r.Files[0].Path.Replace('/', '\\');
            if (r.Files.Count > 1) { int cut = p.IndexOf('\\'); if (cut > 0) p = p.Substring(0, cut); else return r.Folder; }
            return System.IO.Path.Combine(r.Folder, p);
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern uint GetCompressedFileSizeW(string path, out uint high);
        static long OnDisk(string path)
        {
            uint high, low = GetCompressedFileSizeW(path, out high);
            if (low == 0xFFFFFFFF && Marshal.GetLastWin32Error() != 0) return 0;
            return ((long)high << 32) | low;
        }

        [DllImport("winsqlite3.dll")] static extern int sqlite3_open_v2(byte[] file, out IntPtr db, int flags, IntPtr vfs);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_prepare_v2(IntPtr db, byte[] sql, int n, out IntPtr stmt, IntPtr tail);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_step(IntPtr stmt);
        [DllImport("winsqlite3.dll")] static extern IntPtr sqlite3_column_blob(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_column_bytes(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern long sqlite3_column_int64(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_finalize(IntPtr stmt);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_close(IntPtr db);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_busy_timeout(IntPtr db, int ms);

        static byte[] Z(string s) { return Encoding.UTF8.GetBytes(s + "\0"); }

        static byte[] Column(IntPtr st, int c)
        {
            int n = sqlite3_column_bytes(st, c);
            var b = new byte[n];
            if (n > 0) Marshal.Copy(sqlite3_column_blob(st, c), b, 0, n);
            return b;
        }

        // Opened read-only for one query, then closed (FDM keeps writing it)
        static List<FdmRow> FdmQuery()
        {
            IntPtr db, st = IntPtr.Zero;
            if (sqlite3_open_v2(Z("file:" + FdmDb.Replace('\\', '/') + "?mode=ro"), out db, 0x1 | 0x40, IntPtr.Zero) != 0) { sqlite3_close(db); return null; } // READONLY | URI
            try
            {
                sqlite3_busy_timeout(db, 500);
                if (sqlite3_prepare_v2(db, Z("SELECT id, title, destinationPath, files FROM downloads WHERE finishedTime = 0"), -1, out st, IntPtr.Zero) != 0) return null;
                var rows = new List<FdmRow>();
                int rc;
                while ((rc = sqlite3_step(st)) == 100) // SQLITE_ROW
                {
                    List<FdmFile> files = QFiles(Column(st, 3));
                    if (files == null || files.Count == 0) continue;
                    string title = Encoding.UTF8.GetString(Column(st, 1)).Trim();
                    if (title.Length == 0) title = files[0].Path.Split('/', '\\')[0]; // (FDM leaves it empty for many)
                    rows.Add(new FdmRow { Id = sqlite3_column_int64(st, 0), Name = title, Folder = Encoding.UTF8.GetString(Column(st, 2)).Replace('/', '\\'), Files = files });
                }
                return rc == 101 ? rows : null; // SQLITE_DONE (else busy: keep the last list)
            }
            finally { if (st != IntPtr.Zero) sqlite3_finalize(st); sqlite3_close(db); }
        }

        // FDM's "files" column: a Qt QDataStream (big-endian) list of maps: count, then per file count + (QString key,
        // QVariant value) pairs. QString = byte length + UTF-16BE (0xFFFFFFFF null); QVariant = uint type, null byte, data.
        // We need "path" (under destinationPath), "tmpPath" (the .fdmdownload name while unfinished) and "size".
        // Null if anything is unreadable (an unknown type: that row is skipped).
        internal static List<FdmFile> QFiles(byte[] b)
        {
            int p = 0;
            try
            {
                var list = new List<FdmFile>();
                uint n = U32(b, ref p);
                if (n > 100000) return null;
                for (uint i = 0; i < n; i++)
                {
                    var f = new FdmFile();
                    uint keys = U32(b, ref p);
                    for (uint k = 0; k < keys; k++)
                    {
                        string key = QString(b, ref p);
                        object v = QVariant(b, ref p, 0);
                        if (key == "path") f.Path = v as string;
                        else if (key == "tmpPath") f.Tmp = v as string;
                        else if (key == "size" && v is long) f.Size = (long)v;
                    }
                    if (!string.IsNullOrEmpty(f.Path)) list.Add(f);
                }
                return list;
            }
            catch (Exception) { return null; } // (ran off the end, or a type we don't know)
        }

        static uint U32(byte[] b, ref int p) { if (p + 4 > b.Length) throw new IndexOutOfRangeException(); uint v = (uint)(b[p] << 24 | b[p + 1] << 16 | b[p + 2] << 8 | b[p + 3]); p += 4; return v; }
        static long I64(byte[] b, ref int p) { long hi = U32(b, ref p); return hi << 32 | U32(b, ref p); }

        static string QString(byte[] b, ref int p)
        {
            uint n = U32(b, ref p);
            if (n == 0xFFFFFFFF) return null;
            if (n > b.Length - p) throw new IndexOutOfRangeException();
            string s = Encoding.BigEndianUnicode.GetString(b, p, (int)n);
            p += (int)n;
            return s;
        }

        static object QVariant(byte[] b, ref int p, int depth)
        {
            if (depth > 8) throw new InvalidDataException();
            uint t = U32(b, ref p);
            p++; // (the null flag)
            switch (t)
            {
                case 1: p++; return null;                                          // bool
                case 2: case 3: return (long)(int)U32(b, ref p);                   // int, uint
                case 4: case 5: return I64(b, ref p);                              // long long
                case 6: p += 8; return null;                                       // double
                case 10: return QString(b, ref p);
                case 11: { uint n = U32(b, ref p); for (uint i = 0; i < n; i++) QString(b, ref p); return null; } // string list
                case 12: { uint n = U32(b, ref p); if (n != 0xFFFFFFFF) { if (n > b.Length - p) throw new IndexOutOfRangeException(); p += (int)n; } return null; } // byte array (a bad length looped forever)
                case 9: { uint n = U32(b, ref p); for (uint i = 0; i < n; i++) QVariant(b, ref p, depth + 1); return null; } // list
                case 8: case 28: { uint n = U32(b, ref p); for (uint i = 0; i < n; i++) { QString(b, ref p); QVariant(b, ref p, depth + 1); } return null; } // map, hash
            }
            throw new InvalidDataException();
        }

        // ---------------------------------------------------------- text

        public static string Size(double bytes)
        {
            string[] u = { "B", "KB", "MB", "GB", "TB" };
            int k = 0;
            while (bytes >= 1000 && k < u.Length - 1) { bytes /= 1024; k++; }
            return (bytes >= 100 || k == 0 ? bytes.ToString("0") : bytes.ToString("0.#")) + " " + u[k];
        }

        // The card's line: "Steam · 42% · 3.1 MB/s · 2 min left", "Browser · 120 MB · 2 MB/s", "Epic Games · downloading"
        public static string Describe(Item i)
        {
            var parts = new List<string> { i.Source };
            if (i.Finished) { parts.Add("Done"); if (i.Total > 0) parts.Add(Size(i.Total)); return string.Join("  ·  ", parts); }
            if (i.Frac >= 0) parts.Add((int)(i.Frac * 100) + "%");
            if (i.Done > 0) parts.Add(Size(i.Done) + (i.Total > 0 ? " of " + Size(i.Total) : ""));
            if (i.Speed > 0) parts.Add(Size(i.Speed) + "/s");
            if (i.Left != null) parts.Add(Eta(i.Left.Value));
            if (parts.Count == 1) parts.Add("downloading");
            return string.Join("  ·  ", parts);
        }

        public static string Eta(TimeSpan t)
        {
            return t.TotalSeconds < 60 ? "less than a minute left" : t.TotalMinutes < 60 ? (int)Math.Ceiling(t.TotalMinutes) + " min left" : (int)t.TotalHours + " h " + t.Minutes + " min left";
        }

        // ---------------------------------------------------------- self-check (the parsers; no disk)

        public static string Check()
        {
            var fails = new List<string>();
            Acf a = ParseAcf("\"AppState\"\n{\n\t\"appid\"\t\t\"1091500\"\n\t\"name\"\t\t\"Cyberpunk 2077\"\n\t\"StateFlags\"\t\t\"1026\"\n\t\"BytesToDownload\"\t\t\"2000\"\n\t\"BytesDownloaded\"\t\t\"500\"\n}");
            if (a == null || a.Name != "Cyberpunk 2077" || a.Done != 500 || a.Total != 2000 || !SteamBusy(a.Flags)) fails.Add("acf");
            Acf q2 = ParseAcf("\"appid\"\t\"7\"\n\"name\"\t\"The \\\"X\\\" Game\"\n\"installdir\"\t\"X Game\"\n"); // (GameLib.Steam reads its games with this too)
            if (q2 == null || q2.Name != "The \"X\" Game" || q2.Dir != "X Game") fails.Add("acf quotes");
            if (SteamBusy(4) || SteamBusy(6) || SteamBusy(1024 | 512) || !SteamBusy(4 | 1048576)) fails.Add("steam flags");
            if (!Partial(@"C:\d\a.zip.crdownload") || !Partial(@"C:\d\b.iso.part") || Partial(@"C:\d\a.zip") || Final(@"C:\d\a.zip.crdownload") != @"C:\d\a.zip") fails.Add("partial names");
            List<string[]> e = EpicStarts("[1]LogBPSInstallerConfig: Build Config: InstallDirectory: C:/ProgramData/Epic/EpicGamesLauncher/Data/EMS/EpicGamesLauncher\r\n[1]LogBPSInstallerConfig: Build Config: StagingDirectory: C:/ProgramData/Epic/EpicGamesLauncher/Data/EMS/stage\r\n" +
                "[2]LogBPSInstallerConfig: Build Config: InstallDirectory: D:/Epic Games/Fortnite\r\n[2]LogBPSInstallerConfig: Build Config: StagingDirectory: D:/Epic Games/Fortnite/.egstore/bps\r\n");
            if (e.Count != 1 || e[0][0] != @"D:\Epic Games\Fortnite" || e[0][1] != @"D:\Epic Games\Fortnite\.egstore\bps") fails.Add("epic log");
            // FDM: one file map {path, tmpPath, size, sections: [ {done} ], details: {fps}} and a second with only a path
            var q = new List<byte>();
            Action<uint> u = v => q.AddRange(new[] { (byte)(v >> 24), (byte)(v >> 16), (byte)(v >> 8), (byte)v });
            Action<string> s = v => { byte[] x = Encoding.BigEndianUnicode.GetBytes(v); u((uint)x.Length); q.AddRange(x); };
            Action<uint> type = t => { u(t); q.Add(0); };
            u(2); u(5);
            s("path"); type(10); s("Show/ep1.mkv");
            s("tmpPath"); type(10); s("Show/ep1.mkv.fdmdownload");
            s("size"); type(4); u(1); u(5);              // 4294967301
            s("sections"); type(9); u(1); type(28); u(1); s("done"); type(4); u(0); u(7);
            s("details"); type(28); u(1); s("fps"); type(2); u(25);
            u(1); s("path"); type(10); s("Show/ep2.mkv");
            List<FdmFile> files = QFiles(q.ToArray());
            if (files == null || files.Count != 2 || files[0].Path != "Show/ep1.mkv" || files[0].Tmp != "Show/ep1.mkv.fdmdownload" || files[0].Size != 4294967301L || files[1].Path != "Show/ep2.mkv")
                fails.Add("fdm files");
            if (QFiles(new byte[] { 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0x70, 0, 0, 0, 77, 0 }) != null) fails.Add("fdm bad blob");
            if (Target(new FdmRow { Folder = @"D:\", Files = files }) != @"D:\Show" || Size(1536) != "1.5 KB" || Size(120 * 1048576.0) != "120 MB") fails.Add("text");
            var i = new Item();
            DateTime t0 = DateTime.UtcNow;
            Sample(i, 0, t0); Sample(i, 2000, t0.AddSeconds(2));
            if (Math.Abs(i.Speed - 1000) > 1 || i.Alive != t0.AddSeconds(2)) fails.Add("speed");
            return (fails.Count == 0 ? "PASS" : "FAIL " + string.Join(", ", fails)) + " downloads check: Steam manifests, partial files, Epic log, FDM file list, speed";
        }
    }
}
