// Sender photos for notification banners (a Slack or WhatsApp contact's picture). Windows' notification API only gives
// a notification's text, so the picture's address is read from Windows' own notification database (read-only, with
// the SQLite that ships in Windows), then loaded once (web address, a file, or the app's own data folder) and kept.
// Banners show the app icon at once and swap in the photo when it's ready, so nothing waits for it.
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glass
{
    public static class Photos
    {
        static readonly Dictionary<uint, ImageSource> byId = new Dictionary<uint, ImageSource>();   // null = none
        static readonly Dictionary<string, ImageSource> bySource = new Dictionary<string, ImageSource>(); // the same sender's photo is shared

        // done(photo) runs on the UI thread, only when the notification has a photo
        public static void For(Note x, Action<ImageSource> done)
        {
            ImageSource have;
            if (byId.TryGetValue(x.Id, out have)) { if (have != null) done(have); return; }
            uint id = x.Id; string aumid = x.Aumid;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                string src = null; ImageSource img = null;
                try { src = Source(id); } catch (Exception e) { Log.Write("photo lookup: " + e.Message); }
                if (src != null)
                {
                    bool known;
                    lock (bySource) known = bySource.TryGetValue(src, out img);
                    if (!known) { img = Load(src, aumid); if (img != null) lock (bySource) { if (bySource.Count > 200) bySource.Clear(); bySource[src] = img; } } // (a failed load, e.g. offline, is tried again next time)
                }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (byId.Count > 500) byId.Clear();
                    byId[id] = img;
                    if (img != null) done(img);
                }));
            });
        }

        // ---- the picture's address, from the toast's XML in wpndatabase.db

        [DllImport("winsqlite3.dll")] static extern int sqlite3_open_v2(byte[] file, out IntPtr db, int flags, IntPtr vfs);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_prepare_v2(IntPtr db, byte[] sql, int n, out IntPtr stmt, IntPtr tail);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_bind_int64(IntPtr stmt, int i, long v);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_step(IntPtr stmt);
        [DllImport("winsqlite3.dll")] static extern IntPtr sqlite3_column_blob(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_column_bytes(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_finalize(IntPtr stmt);
        [DllImport("winsqlite3.dll")] static extern long sqlite3_column_int64(IntPtr stmt, int col);
        [DllImport("winsqlite3.dll")] static extern int sqlite3_close(IntPtr db);
        static byte[] Z(string s) { return Encoding.UTF8.GetBytes(s + "\0"); }

        static string Source(uint id) { string xml = Payload(id); return xml == null ? null : PhotoIn(xml); }

        // The toast's XML (Toasts.cs reads its click target and buttons from it); null when it can't be read
        static readonly string DbUri = "file:" + Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Microsoft\Windows\Notifications\wpndatabase.db").Replace('\\', '/') + "?mode=ro";

        public static string Payload(uint id)
        {
            IntPtr db, st = IntPtr.Zero;
            if (sqlite3_open_v2(Z(DbUri), out db, 0x1 | 0x40, IntPtr.Zero) != 0) { sqlite3_close(db); return null; } // READONLY | URI
            try
            {
                if (sqlite3_prepare_v2(db, Z("SELECT Payload FROM Notification WHERE Id = ?1"), -1, out st, IntPtr.Zero) != 0) return null;
                sqlite3_bind_int64(st, 1, id);
                if (sqlite3_step(st) != 100) return null; // SQLITE_ROW
                int n = sqlite3_column_bytes(st, 0);
                if (n <= 0) return null;
                var b = new byte[n];
                Marshal.Copy(sqlite3_column_blob(st, 0), b, 0, n);
                return Encoding.UTF8.GetString(b);
            }
            finally { if (st != IntPtr.Zero) sqlite3_finalize(st); sqlite3_close(db); }
        }

        // The newest notification's number and how many there are, from Windows' notification database: a cheap way to
        // notice a new (or removed) one at once. -1 when it can't be read.
        // (one read-only connection kept open: opening the database each time cost ~4 ms of CPU per check)
        static IntPtr latestDb, latestSt;
        static readonly object latestLock = new object();
        static bool latestFailed;

        // --shot self-check: the probe reads Windows' notification file (if it can't, banners are up to 30 s late)
        public static string ProbeCheck() { return (Latest() >= 0 ? "PASS" : "FAIL") + " notification probe reads Windows' notification file"; }
        [DllImport("winsqlite3.dll")] static extern int sqlite3_reset(IntPtr stmt);

        public static long Latest()
        {
            lock (latestLock)
            {
                if (latestSt == IntPtr.Zero)
                {
                    if (sqlite3_open_v2(Z(DbUri), out latestDb, 0x1 | 0x40, IntPtr.Zero) != 0 ||
                        sqlite3_prepare_v2(latestDb, Z("SELECT MAX(Id), COUNT(*) FROM Notification WHERE Type NOT IN ('badge', 'tile')"), -1, out latestSt, IntPtr.Zero) != 0)
                    {
                        sqlite3_close(latestDb); latestDb = latestSt = IntPtr.Zero;
                        if (!latestFailed) { latestFailed = true; Log.Write("notification probe: Windows' notification file can't be read; banners fall back to the 30 s check"); }
                        return -1;
                    }
                }
                int rc = sqlite3_step(latestSt);
                if (rc == 100) { long k = sqlite3_column_int64(latestSt, 0) * 100000 + sqlite3_column_int64(latestSt, 1); sqlite3_reset(latestSt); return k; } // SQLITE_ROW
                sqlite3_finalize(latestSt); sqlite3_close(latestDb); latestDb = latestSt = IntPtr.Zero; // (an error: opened again next time)
                if (!latestFailed) { latestFailed = true; Log.Write("notification probe: reading Windows' notification file failed (" + rc + "); banners fall back to the 30 s check"); }
                return -1;
            }
        }

        // The app-logo-override image of a toast (that's where apps put the sender's picture)
        public static string PhotoIn(string xml)
        {
            foreach (Match m in Regex.Matches(xml, "<image\\b[^>]*>", RegexOptions.IgnoreCase))
            {
                if (m.Value.IndexOf("appLogoOverride", StringComparison.OrdinalIgnoreCase) < 0) continue;
                Match src = Regex.Match(m.Value, "src\\s*=\\s*\"([^\"]+)\"");
                if (src.Success) return WebUtility.HtmlDecode(src.Groups[1].Value);
            }
            return null;
        }

        // ---- loading it: web address, local file, or the app's own data folder (ms-appdata)

        static ImageSource Load(string src, string aumid)
        {
            try
            {
                byte[] bytes = null;
                if (src.StartsWith("https://", StringComparison.OrdinalIgnoreCase) || src.StartsWith("http://", StringComparison.OrdinalIgnoreCase))
                {
                    using (var res = Http.Open(src, 5000)) using (var s = res.GetResponseStream()) using (var mem = new MemoryStream())
                    {
                        var buf = new byte[16384]; int got;
                        while ((got = s.Read(buf, 0, buf.Length)) > 0) { mem.Write(buf, 0, got); if (mem.Length > 3 * 1024 * 1024) return null; } // (a contact photo, not a 3 MB+ file)
                        bytes = mem.ToArray();
                    }
                }
                else
                {
                    string file = LocalPath(src, aumid);
                    if (file == null || !File.Exists(file) || new FileInfo(file).Length > 3 * 1024 * 1024) return null;
                    bytes = File.ReadAllBytes(file);
                }
                if (!Plain(bytes)) return null;
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.DecodePixelWidth = 96;
                bmp.StreamSource = new MemoryStream(bytes);
                bmp.EndInit();
                bmp.Freeze();
                return bmp;
            }
            catch { return null; } // offline, gone, or not a picture: the app icon stays
        }

        // PNG, JPEG or GIF only: decoded by Windows' own codecs, never an add-on one (HEIF, WebP, RAW) inside elevated Glass
        static bool Plain(byte[] b)
        {
            return b.Length > 4 && ((b[0] == 0x89 && b[1] == 'P' && b[2] == 'N' && b[3] == 'G') || (b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF) || (b[0] == 'G' && b[1] == 'I' && b[2] == 'F' && b[3] == '8'));
        }

        static string LocalPath(string src, string aumid)
        {
            // Never a network path: opening \\host\share makes elevated Glass send the user's NTLM hash, and a dead host stalls the thread
            if (src.StartsWith("file:", StringComparison.OrdinalIgnoreCase)) { var u = new Uri(src); return u.IsUnc || u.Host.Length > 0 ? null : u.LocalPath; }
            if (src.StartsWith(@"\\") || src.StartsWith("//")) return null;
            if (Path.IsPathRooted(src)) return src;
            Match m = Regex.Match(src, "^ms-appdata:///(local|roaming|temp)/(.+)$", RegexOptions.IgnoreCase);
            if (!m.Success || aumid == null || aumid.IndexOf('!') < 0) return null;
            string family = aumid.Substring(0, aumid.IndexOf('!')); // a Store app's package family name
            string state = m.Groups[1].Value.ToLowerInvariant() == "local" ? "LocalState" : m.Groups[1].Value.ToLowerInvariant() == "roaming" ? "RoamingState" : "TempState";
            string root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Packages", family, state);
            string full = Path.GetFullPath(Path.Combine(root, Uri.UnescapeDataString(m.Groups[2].Value).Replace('/', '\\')));
            return full.StartsWith(root, StringComparison.OrdinalIgnoreCase) ? full : null; // (never outside that app's folder)
        }

        // --shot self-check for PhotoIn
        public static string Check()
        {
            string a = PhotoIn("<toast><visual><binding template=\"ToastGeneric\"><text>x</text><image placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"https://a.b/c.png?x=1&amp;y=2\"/></binding></visual></toast>");
            string b = PhotoIn("<toast><visual><binding><image src=\"ms-appdata:///local/p.png\" placement=\"appLogoOverride\"/><image placement=\"hero\" src=\"h.png\"/></binding></visual></toast>");
            string c = PhotoIn("<toast><visual><binding><image placement=\"hero\" src=\"h.png\"/></binding></visual></toast>");
            bool ok = a == "https://a.b/c.png?x=1&y=2" && b == "ms-appdata:///local/p.png" && c == null
                && Plain(new byte[] { 0x89, 0x50, 0x4E, 0x47, 0x0D }) && Plain(new byte[] { 0xFF, 0xD8, 0xFF, 0xE0, 0 }) && !Plain(Encoding.ASCII.GetBytes("\0\0\0\u0018ftypheic")); // (HEIF: refused)
            return (ok ? "PASS" : "FAIL") + " notification photo check";
        }

        // self-check: LocalPath takes a local file and refuses network (UNC) paths
        public static string LocalPathCheck()
        {
            var fails = new List<string>();
            if (LocalPath(@"C:\Users\a.png", null) != @"C:\Users\a.png") fails.Add("local path");
            if (LocalPath("file:///C:/Users/a.png", null) != @"C:\Users\a.png") fails.Add("local file uri");
            foreach (string bad in new[] { @"\\host\s\a.png", "file://host/s/a.png", "//host/s/a.png", @"\\?\UNC\host\s\a.png" })
                if (LocalPath(bad, null) != null) fails.Add(bad);
            return fails.Count == 0 ? "PASS notification photo local-path check" : "FAIL notification photo local-path check: " + string.Join(", ", fails);
        }
    }
}
