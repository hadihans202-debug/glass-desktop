// Spotlight (Alt+Space): a glass search bar for apps and files, like macOS. Files come from Windows' own
// search index, so there's no extra indexing.
// Apps grid (Alt+F1 or the dock): a full-screen glass grid of every app, with search.
using System;
using System.Collections.Generic;
using System.Data.OleDb;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public class Hit
    {
        public string Name, Detail, Icon;
        public string Glyph; // shown when there's no icon (commands, Settings pages, answers)
        public AppEntry App;
        public string File;
        public Action Run;
        public int Score;
        public string Kind;        // app, game, cmd, file, folder, setting, web, answer, friday, other (set by Spotlight when it lists the hit)
        public DateTime? Modified; // files: when changed (the row's "2 days ago")
        public Answer Ans;         // an instant answer: the big card (Answers.cs)
    }

    public static class Search
    {
        public static int ScoreName(string name, string q)
        {
            if (string.IsNullOrEmpty(q)) return 0;
            string n = name.ToLowerInvariant();
            q = q.ToLowerInvariant();
            if (n == q) return 120;
            if (n.StartsWith(q)) return 100;
            if (n.Split(' ', '-', '.', '_').Any(w => w.StartsWith(q))) return 75;
            string initials = new string(n.Split(' ', '-', '_').Where(w => w.Length > 0).Select(w => w[0]).ToArray());
            if (initials.StartsWith(q)) return 60;
            if (n.Contains(q)) return 40;
            return 0;
        }

        public static List<Hit> Apps(string q, int max)
        {
            return Catalog.Apps
                .Select(a => new Hit { Name = a.Name, Detail = "App", App = a, Icon = a.Parsing, Score = ScoreName(a.Name, q) + Math.Min(40, Usage.Of(a.Id) * 4) })
                .Where(h => h.Score > Math.Min(40, Usage.Of(h.App.Id) * 4))
                .OrderByDescending(h => h.Score).ThenBy(h => h.Name.Length).Take(max).ToList();
        }

        // Windows Search index: files and folders in your user folder (not AppData) by name or by what's inside;
        // name matches first, newest first
        public static List<Hit> Files(string q, int max)
        {
            var list = new List<Hit>();
            q = q.Trim();
            if (q.Length < 2 || max <= 0) return list;
            string safe = q.Replace("'", "''").Replace("%", "").Replace("[", "");
            string scope = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile).Replace('\\', '/');
            // Name matches in their own query, then content matches for the slots left (one query with OR let new files
            // that merely mention the word fill the TOP and push out the file with that name)
            // Word-prefix matches (CONTAINS), and the path filters below in C#: NOT LIKE '%\AppData\%' in the SQL took ~5 s, this ~0.2 s
            string head = "SELECT TOP " + (max * 8) + " System.ItemPathDisplay, System.ItemNameDisplay FROM SystemIndex WHERE SCOPE='file:" + scope + "' AND ",
                tail = " ORDER BY System.DateModified DESC", word = "'\"" + safe.Replace("\"", "") + "*\"')";
            string byName = "CONTAINS(System.ItemNameDisplay, " + word, byText = "CONTAINS(*, " + word;
            try
            {
                using (var con = new OleDbConnection("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';"))
                {
                    con.Open();
                    foreach (string where in new[] { byName, byText })
                    {
                        if (list.Count >= max) break;
                        using (var cmd = new OleDbCommand(head + where + tail, con))
                        using (OleDbDataReader r = cmd.ExecuteReader())
                            while (r.Read())
                            {
                                string path = r.GetValue(0) as string, name = r.GetValue(1) as string;
                                // dot folders (~\.cache, ~\.vscode) hold tool files, not documents; nor do AppData and node_modules
                                if (path == null || path.IndexOf("\\.", StringComparison.Ordinal) >= 0 || path.IndexOf("\\AppData\\", StringComparison.OrdinalIgnoreCase) >= 0
                                    || path.IndexOf("\\node_modules\\", StringComparison.OrdinalIgnoreCase) >= 0 || list.Any(h => h.File == path)) continue;
                                list.Add(FileHit(path, name));
                                if (list.Count >= max) break;
                            }
                    }
                }
            }
            catch (Exception e)
            {
                Log.Write("search: " + e.Message);
                // shortcut: names at the top of Desktop/Documents/Downloads only, when the index can't be asked
                foreach (string dir in new[] { Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
                                               Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads") })
                    try { list.AddRange(Directory.EnumerateFileSystemEntries(dir, "*" + q + "*").Take(max).Select(p => FileHit(p, null))); } catch { }
            }
            return list.OrderBy(h => ScoreName(h.Name, q) > 0 ? 0 : 1).Take(max).ToList();
        }

        // Detail is how long ago it changed ("2 days ago"); the folder shows in the preview pane
        public static Hit FileHit(string path, string name)
        {
            bool dir = Directory.Exists(path);
            DateTime? when = null;
            try { when = dir ? Directory.GetLastWriteTime(path) : System.IO.File.GetLastWriteTime(path); } catch { }
            return new Hit { Name = name ?? Path.GetFileName(path), Detail = when.HasValue ? Recents.Age(when.Value) : "", File = path, Icon = path, Kind = dir ? "folder" : "file", Modified = when };
        }

        public static void Open(Hit h)
        {
            if (h.Run != null) { h.Run(); return; }
            if (h.App != null) { Catalog.Launch(h.App); return; }
            if (h.File != null) { Usage.Bump(h.File); Catalog.Open(h.File); }
        }

        public static void Reveal(Hit h)
        {
            if (h.File != null) { try { Process.Start("explorer.exe", "/select,\"" + h.File + "\""); } catch { } }
        }
    }

    // Right-click on an app or file in Spotlight or Apps: what Windows' Start menu offers
    public static class AppMenu
    {
        static GlassMenu.Row Row(string text, Action run) { return new GlassMenu.Row(text, run); }

        public static List<GlassMenu.Row> For(Hit h, Action close)
        {
            AppEntry a = h.App;
            string exe = a != null ? a.Exe : h.File != null && h.File.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? h.File : null;
            string where = exe ?? h.File;
            var rows = new List<GlassMenu.Row> { Row("Open", () => { close(); Search.Open(h); }) };
            // Glass runs as admin, so these start as admin without Windows' prompt.
            // Apps: Windows' own "Run as administrator" on the Start entry, so shortcuts keep their arguments
            // (Discord's entry is Update.exe --processStart Discord.exe; starting Update.exe alone would be wrong).
            // Shown when Start offers it: most Store apps do too (WhatsApp, Spotify, Claude), a few don't (Calculator).
            if (a != null && (a.Aumid == null || HasAdminVerb(a)))
                rows.Add(Row("Run as administrator", () => { close(); RunAsAdmin(a); }));
            // Files: no Windows prompt means no publisher check either, so this asks once first
            else if (exe != null)
                rows.Add(Row("Run as administrator…", () =>
                {
                    POINT p;
                    Native.GetCursorPos(out p);
                    GlassMenu.Show(new List<GlassMenu.Row>
                    {
                        Row("Run " + Path.GetFileName(exe) + " as administrator", () =>
                        {
                            close();
                            try { Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true, Verb = "runas", WorkingDirectory = Path.GetDirectoryName(exe) }); }
                            catch (Exception e) { Log.Write(e); }
                        }),
                        Row("Cancel", () => { }),
                    }, new Point(p.X / App.SystemDpi, p.Y / App.SystemDpi), false, true);
                }));
            if (where != null) rows.Add(Row("Open file location", () => { close(); Search.Reveal(new Hit { File = where }); }));
            if (h.File != null) rows.Add(Row("Copy as path", () => Clipboard.SetText("\"" + h.File + "\"")));
            string target = a != null ? a.Parsing : h.File;
            if (target != null) rows.Add(Row("Create Desktop shortcut", () => DesktopShortcut(target, a != null ? a.Name : Path.GetFileNameWithoutExtension(h.File))));
            if (where != null) rows.Add(Row("Properties", () => { close(); Properties(where); }));
            if (a != null && a.Aumid != null && a.Aumid.Contains("!")) // a Store app's own page: reset, repair, background permissions
                rows.Add(Row("App settings", () => { close(); Catalog.Open("ms-settings:appsfeatures-app?" + a.Aumid.Split('!')[0]); }));
            if (a != null)
            {
                rows.Add(GlassMenu.Row.Line);
                rows.Add(Row("Keep in Dock", () => { if (App.Dock != null) App.Dock.Pin(a); }));
                // Store apps uninstall in Settings, desktop apps in Programs and Features (as Windows does)
                rows.Add(Row("Uninstall…", () => { close(); Catalog.Open(a.Aumid != null ? "ms-settings:appsfeatures" : "appwiz.cpl"); }));
            }
            return rows;
        }

        // The Dock's basics, like the taskbar's menu for a pinned app (only for apps in Start)
        public static void DockRows(List<GlassMenu.Row> rows, AppEntry a)
        {
            if (a.Aumid == null || HasAdminVerb(a)) rows.Add(Row("Run as administrator", () => RunAsAdmin(a)));
            rows.Add(Row("Create Desktop shortcut", () => DesktopShortcut(a.Parsing, a.Name)));
            if (a.Exe != null) rows.Add(Row("Open file location", () => Search.Reveal(new Hit { File = a.Exe })));
        }

        // Spotlight and Apps hide when they lose the focus, but their own right-click menu takes it: hide only once the
        // menu is gone and something else is in front (back to the search when the menu was just closed)
        public static void OnDeactivated(Window w, Action hide, Func<bool> hiding)
        {
            if (!GlassMenu.IsOpen) { hide(); return; }
            Action back = null;
            back = () =>
            {
                GlassMenu.MenuClosed -= back;
                w.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!w.IsVisible || w.IsActive || hiding()) return; // (hiding: a row opened something; it keeps the focus)
                    if (GlassMenu.IsOpen) { OnDeactivated(w, hide, hiding); return; } // (a follow-up menu: Run as administrator…)
                    int pid;
                    Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
                    if (pid == Native.Pid) w.Activate(); else hide();
                }));
            };
            GlassMenu.MenuClosed += back;
        }

        // A shortcut on the Desktop, made the way Start makes one (to the app's entry, so Store apps and an app's own
        // arguments work too). target: "shell:AppsFolder\<id>" or a file path. An existing one of that name is kept.
        public static void DesktopShortcut(string target, string name) { Shortcut(target, name, Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)); }
        public static string Shortcut(string target, string name, string folder)
        {
            IntPtr pidl = IntPtr.Zero;
            object link = null;
            try
            {
                string file = Path.Combine(folder, string.Concat(name.Split(Path.GetInvalidFileNameChars())).Trim() + ".lnk");
                if (File.Exists(file)) return file;
                uint attrs;
                if (SHParseDisplayName(target, IntPtr.Zero, out pidl, 0, out attrs) != 0 || pidl == IntPtr.Zero) { Log.Write("desktop shortcut: no such item"); return null; }
                link = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("00021401-0000-0000-C000-000000000046")));
                ((IShellLinkIds)link).SetIDList(pidl);
                ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Save(file, true);
                return file;
            }
            catch (Exception e) { Log.Write(e); return null; }
            finally
            {
                if (pidl != IntPtr.Zero) System.Runtime.InteropServices.Marshal.FreeCoTaskMem(pidl);
                if (link != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(link);
            }
        }

        // Windows' Properties window for a file or program
        static void Properties(string path)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace(Path.GetDirectoryName(path)).ParseName(Path.GetFileName(path));
                if (item != null) item.InvokeVerb("properties");
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
        }

        [System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
        static extern int SHParseDisplayName(string name, IntPtr bindCtx, out IntPtr pidl, uint want, out uint attrs);

        [System.Runtime.InteropServices.ComImport, System.Runtime.InteropServices.Guid("000214F9-0000-0000-C000-000000000046"),
         System.Runtime.InteropServices.InterfaceType(System.Runtime.InteropServices.ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellLinkIds // IShellLinkW, only up to the slot used
        {
            void GetPath(IntPtr file, int cch, IntPtr fd, int flags);
            void GetIDList(out IntPtr pidl);
            void SetIDList(IntPtr pidl);
        }

        // Whether Start's own menu for the app has "Run as administrator" (the verb's name is the only way Windows
        // lists it here). shortcut: matches the English name, add other languages if Windows isn't in English.
        static readonly Dictionary<string, bool> adminVerb = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        public static bool AdminCached(AppEntry a) { bool known; lock (adminVerb) return adminVerb.TryGetValue(a.Id, out known) && known; }

        static bool HasAdminVerb(AppEntry a)
        {
            bool known;
            lock (adminVerb) if (adminVerb.TryGetValue(a.Id, out known)) return known; // (asking Windows loads every right-click add-on: 60-250 ms)
            known = AskAdminVerb(a);
            lock (adminVerb) adminVerb[a.Id] = known;
            return known;
        }

        // Runs then() on the UI thread once Windows' verb list for a Store app is known (a desktop app needs none, so at once). The first ask
        // loads every right-click add-on (60-250 ms): done on a background thread so the screen doesn't freeze; later asks are cached.
        public static void WhenReady(AppEntry a, Action then)
        {
            bool known;
            if (a.Aumid == null) { then(); return; }
            lock (adminVerb) known = adminVerb.ContainsKey(a.Id);
            if (known) { then(); return; }
            var ui = Dispatcher.CurrentDispatcher;
            var t = new System.Threading.Thread(() =>
            {
                try { HasAdminVerb(a); } catch (Exception e) { Log.Write(e); }
                ui.BeginInvoke(then);
            }) { IsBackground = true };
            t.SetApartmentState(System.Threading.ApartmentState.STA);
            t.Start();
        }

        static bool AskAdminVerb(AppEntry a)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace("shell:AppsFolder").ParseName(a.Id);
                if (item == null) return false;
                foreach (dynamic v in item.Verbs())
                {
                    string name = v.Name;
                    if (name != null && name.Replace("&", "").Trim().Equals("Run as administrator", StringComparison.OrdinalIgnoreCase)) return true; // (not "Open terminal as administrator")
                }
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
            return false;
        }

        public static void RunAsAdmin(AppEntry a)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace("shell:AppsFolder").ParseName(a.Id);
                if (item == null) { Log.Write("run as admin: no Start entry for " + a.Id); return; }
                item.InvokeVerb("runas");
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
        }
    }

    // ---------------------------------------------------------------- Apps grid (Launchpad)
}
