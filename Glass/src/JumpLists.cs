// An app's Windows jump list (what the taskbar shows on right-click), for the dock's menu: its tasks (Chrome's
// New window, Spotify's controls...) and its recent/frequent/own-category items (recent files, Chrome's Most visited).
// Recent and frequent come from IApplicationDocumentLists (documented, takes any AppID). Tasks and the app's own
// categories have no API: Windows keeps them in CustomDestinations\<hash>.customDestinations-ms, a list of
// serialized shell links, read here with OleLoadFromStream. Not shown: items the user pinned to the jump list
// (only in the undocumented DestList stream of AutomaticDestinations).
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Media;
using IStream = System.Runtime.InteropServices.ComTypes.IStream;

namespace Glass
{
    public class JumpItem
    {
        public string Name, Target, Args;
        public string With;      // a recent document: opened with this exe (the app the list belongs to), as the taskbar does
        public bool Task;        // from the Tasks part (shown below the documents)
        public ImageSource Icon; // frozen, made on the reading thread
    }

    public static class JumpLists
    {
        const int MaxDocs = 6, MaxTasks = 5;
        static readonly string Recent = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"Microsoft\Windows\Recent");
        static readonly Dictionary<string, KeyValuePair<DateTime, List<JumpItem>>> cache = new Dictionary<string, KeyValuePair<DateTime, List<JumpItem>>>(StringComparer.OrdinalIgnoreCase);
        static readonly Dictionary<string, Thread> reading = new Dictionary<string, Thread>(StringComparer.OrdinalIgnoreCase);

        // The file name Windows uses for an AppID's lists: CRC-64 (reflected, poly 0x92C64265D32139A4, init ~0, no final
        // xor) of the upper-cased ID in UTF-16, in hex without leading zeros. Found by checking candidates against the
        // files on disk ("Chrome" -> 5d696d521de238c3, "Microsoft.Windows.Explorer" -> f01b4d95cf55d32a)
        public static string Hash(string appId)
        {
            ulong crc = ~0UL;
            foreach (byte b in Encoding.Unicode.GetBytes(appId.ToUpperInvariant()))
            {
                crc ^= b;
                for (int k = 0; k < 8; k++) crc = (crc & 1) != 0 ? (crc >> 1) ^ 0x92C64265D32139A4UL : crc >> 1;
            }
            return crc.ToString("x");
        }

        public static string Check()
        {
            bool ok = Hash("Chrome") == "5d696d521de238c3" && Hash("Microsoft.Windows.Explorer") == "f01b4d95cf55d32a";
            return (ok ? "PASS" : "FAIL") + " jump list AppID hash";
        }

        static bool HasLists(string appId)
        {
            string h = Hash(appId);
            return File.Exists(Path.Combine(Recent, @"CustomDestinations\" + h + ".customDestinations-ms"))
                || File.Exists(Path.Combine(Recent, @"AutomaticDestinations\" + h + ".automaticDestinations-ms"));
        }

        static readonly Guid[] Folders =
        {
            new Guid("5CD7AEE2-2219-4A67-B85D-6C9CE15660CB"), // UserProgramFiles (%LOCALAPPDATA%\Programs)
            new Guid("6D809377-6AF0-444B-8957-A3773F02200E"), // Program Files
            new Guid("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E"), // Program Files (x86)
            new Guid("1AC14E77-02E7-4E5D-B744-2EB1AE5198B7"), // System32
            new Guid("D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27"), // SysWOW64
            new Guid("F38BF404-1D43-42F2-9305-67DE0B28FC23"), // Windows
            new Guid("F1B32785-6FBA-4FCF-9D55-7B8E7F157091"), // LocalAppData
            new Guid("3EB685DB-65F9-4CF6-A03A-E3EF65729F3D"), // RoamingAppData
            new Guid("5E6C858F-0E22-4760-9AFE-EA3317B67173"), // the user's profile
        };

        // The AppID whose jump list to show. A window's or Store app's own ID first; then Start's ID when it isn't a full
        // path (an explicit ID like "Chrome", or Windows' own known-folder form "{7C5A40EF-...}\Steam\steam.exe").
        // Classic exes with neither: Windows makes the ID from the exe path with a known folder swapped for its GUID;
        // which folder it picks isn't documented, so the candidate that has a jump list file wins.
        public static string AppId(string aumid, string startId, string exe)
        {
            if (aumid != null) return aumid;
            if (startId != null && !startId.Contains(":")) return startId;
            if (exe == null) return null;
            // (known-folder lookups and file checks: once per exe for 10 minutes, hovering the dock asks for every icon it passes)
            lock (ids)
            {
                KeyValuePair<DateTime, string> had;
                if (ids.TryGetValue(exe, out had) && (DateTime.UtcNow - had.Key).TotalMinutes < 10) return had.Value;
            }
            string found = FindId(exe);
            lock (ids) { if (ids.Count > 200) ids.Clear(); ids[exe] = new KeyValuePair<DateTime, string>(DateTime.UtcNow, found); }
            return found;
        }

        static readonly Dictionary<string, KeyValuePair<DateTime, string>> ids = new Dictionary<string, KeyValuePair<DateTime, string>>(StringComparer.OrdinalIgnoreCase);

        static string FindId(string exe)
        {
            foreach (Guid g in Folders)
            {
                string root = Native.KnownFolder(g);
                if (root == null || !exe.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)) continue;
                string id = "{" + g.ToString().ToUpperInvariant() + "}" + exe.Substring(root.TrimEnd('\\').Length);
                if (HasLists(id)) return id;
            }
            return exe;
        }

        // The list, read off the UI thread and kept a minute. Waits at most waitMs (the right-click must stay snappy):
        // null if it isn't ready yet (it still lands in the cache for the next right-click)
        public static List<JumpItem> Get(string appId, string exe, int waitMs)
        {
            Thread t;
            List<JumpItem> stale = null; // (while refreshing, the minute-old list beats an empty menu)
            bool start = false;
            lock (cache)
            {
                KeyValuePair<DateTime, List<JumpItem>> had;
                if (cache.TryGetValue(appId, out had)) { if ((DateTime.UtcNow - had.Key).TotalSeconds < 60) return had.Value; stale = had.Value; }
                if (!reading.TryGetValue(appId, out t))
                {
                    start = true;
                    t = reading[appId] = new Thread(() =>
                {
                    List<JumpItem> list = null;
                    try { list = Read(appId, exe, true); }
                    catch (Exception e) { Log.Write("jump list: " + e.GetType().Name); } // (messages can hold file paths)
                    lock (cache) { reading.Remove(appId); cache[appId] = new KeyValuePair<DateTime, List<JumpItem>>(DateTime.UtcNow, list ?? new List<JumpItem>()); }
                });
                }
            }
            if (start)
            {
                t.SetApartmentState(ApartmentState.STA); // (shell links and IShellItem icons)
                t.IsBackground = true;
                t.Start();
            }
            if (waitMs <= 0 || !t.Join(waitMs)) return stale; // (a read started by hovering is waited for too)
            lock (cache) { KeyValuePair<DateTime, List<JumpItem>> got; return cache.TryGetValue(appId, out got) ? got.Value : stale; }
        }

        // Synchronous: documents (the app's own categories, then recent/frequent) first, then tasks
        public static List<JumpItem> Read(string appId, string exe, bool icons)
        {
            var docs = new List<JumpItem>();
            var tasks = new List<JumpItem>();
            var known = new List<int>();
            string custom = Path.Combine(Recent, @"CustomDestinations\" + Hash(appId) + ".customDestinations-ms");
            if (File.Exists(custom)) Custom(custom, docs, tasks, known);
            else known.Add(2); // an app that never set a jump list gets Windows' Recent
            // Documents open in this app (not the file type's default one); not for packaged apps, whose exe can't be run directly
            string with = exe != null && !appId.Contains("!") && !Path.GetFileName(exe).Equals("explorer.exe", StringComparison.OrdinalIgnoreCase) ? exe : null;
            foreach (int k in known.Distinct()) if (k == 1 || k == 2) Documents(appId, k == 1 ? 1 : 0, docs, with); // KDC_FREQUENT=1 / KDC_RECENT=2 -> ADLT_FREQUENT=1 / ADLT_RECENT=0
            var list = docs.Where(d => !string.IsNullOrEmpty(d.Name)).GroupBy(d => d.Name).Select(g => g.First()).Take(MaxDocs)
                .Concat(tasks.Where(d => !string.IsNullOrEmpty(d.Name)).Take(MaxTasks)).ToList();
            if (icons)
                foreach (JumpItem j in list)
                    if (j.Target != null && !j.Target.StartsWith(@"\\")) j.Icon = Icons.Load(j.Target, 32); // (a network path could hang)
            return list;
        }

        // ---------------------------------------------------------- CustomDestinations: categories and tasks

        // Format: version, category count, 0; then per category a type (0 = the app's own, with a name and entries;
        // 1 = a known one, Recent/Frequent; 2 = Tasks, with entries) and the footer 0xBABFFBAB. Entries are a CLSID plus
        // that object's IPersistStream data. Anything unexpected stops the reading; what was read stays.
        static void Custom(string path, List<JumpItem> docs, List<JumpItem> tasks, List<int> known)
        {
            try
            {
                byte[] data = File.ReadAllBytes(path);
                if (data.Length < 12 || data.Length > 4 << 20) return;
                IStream s = SHCreateMemStream(data, data.Length);
                if (s == null) return;
                try
                {
                    Int(s); int count = Int(s); Int(s); // version, category count, reserved
                    for (int c = 0; c < count; c++)
                    {
                        int type = Int(s);
                        if (type == 1) known.Add(Int(s));
                        else if (type == 0 || type == 2)
                        {
                            if (type == 0) { int chars = Int16(s); Skip(s, chars * 2); }
                            int n = Int(s);
                            for (int e = 0; e < n; e++)
                            {
                                object o;
                                var cls = new byte[16];
                                s.Read(cls, 16, IntPtr.Zero);
                                if (new Guid(cls) != ShellLinkClass) return; // (the file names the class to create: only ever a shell link)
                                s.Seek(-16, 1, IntPtr.Zero);
                                Guid unk = new Guid("00000000-0000-0000-C000-000000000046");
                                if (OleLoadFromStream(s, ref unk, out o) != 0 || o == null) return;
                                JumpItem j = Item(o, null);
                                Marshal.ReleaseComObject(o);
                                if (j != null) { j.Task = type == 2; (j.Task ? tasks : docs).Add(j); }
                            }
                        }
                        else return;
                        if ((uint)Int(s) != 0xBABFFBAB) return;
                    }
                }
                finally { Marshal.ReleaseComObject(s); }
            }
            catch { } // unreadable: show what was read
        }

        static int Int(IStream s) { var b = new byte[4]; s.Read(b, 4, IntPtr.Zero); return BitConverter.ToInt32(b, 0); }
        static int Int16(IStream s) { var b = new byte[2]; s.Read(b, 2, IntPtr.Zero); return BitConverter.ToUInt16(b, 0); }
        static void Skip(IStream s, int n) { s.Seek(n, 1, IntPtr.Zero); } // STREAM_SEEK_CUR

        // ---------------------------------------------------------- recent / frequent (AutomaticDestinations)

        static void Documents(string appId, int type, List<JumpItem> docs, string with)
        {
            object o = null;
            try
            {
                o = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("86bec222-30f2-47e0-9f25-60d11cd75c28")));
                var lists = (IApplicationDocumentLists)o;
                lists.SetAppID(appId);
                Guid iid = typeof(IObjectArray).GUID, unk = new Guid("00000000-0000-0000-C000-000000000046");
                IObjectArray arr;
                if (lists.GetList(type, MaxDocs * 2, ref iid, out arr) != 0 || arr == null) return;
                uint n;
                arr.GetCount(out n);
                for (uint i = 0; i < n && docs.Count < MaxDocs * 2; i++)
                {
                    object item;
                    if (arr.GetAt(i, ref unk, out item) != 0 || item == null) continue;
                    JumpItem j = Item(item, with);
                    Marshal.ReleaseComObject(item);
                    if (j != null) docs.Add(j);
                }
                Marshal.ReleaseComObject(arr);
            }
            catch { }
            finally { if (o != null) Marshal.ReleaseComObject(o); }
        }

        // ---------------------------------------------------------- one entry: a shell link or a shell item

        static JumpItem Item(object o, string with)
        {
            try
            {
                var link = o as IShellLinkW;
                if (link != null)
                {
                    var sb = new StringBuilder(1024);
                    link.GetPath(sb, sb.Capacity, IntPtr.Zero, 0);
                    string target = sb.ToString();
                    if (target.Length == 0) // (a link to a shell item, not a file: its parsing name)
                    {
                        IntPtr pidl;
                        link.GetIDList(out pidl);
                        if (pidl != IntPtr.Zero) { target = PidlName(pidl, SIGDN_PARSING); Marshal.FreeCoTaskMem(pidl); }
                    }
                    sb.Clear();
                    link.GetArguments(sb, sb.Capacity);
                    string args = sb.ToString(), name = Title(o);
                    // Store apps' items (UWP JumpList API) point nowhere real (Spotify's: "<Desktop>\<its AUMID>"); they
                    // name the app in System.AppUserModel.ID and keep their arguments in property 20
                    string app = Prop(o, AppModel, 5);
                    if (app != null && app.Contains("!") && !File.Exists(target))
                    {
                        target = @"shell:AppsFolder\" + app;
                        args = Prop(o, AppModel, 20) ?? args;
                    }
                    if (string.IsNullOrEmpty(name)) { sb.Clear(); link.GetDescription(sb, sb.Capacity); name = sb.ToString(); }
                    if (string.IsNullOrEmpty(name) && !string.IsNullOrEmpty(target)) name = Path.GetFileNameWithoutExtension(target);
                    if (string.IsNullOrEmpty(target)) return null; // (separators)
                    return new JumpItem { Name = name, Target = target, Args = args };
                }
                var si = o as IShellItem;
                if (si == null) return null;
                string display = Name(si, 0), parsing = Name(si, SIGDN_PARSING);
                if (parsing == null) return null;
                return new JumpItem { Name = display ?? Path.GetFileName(parsing), Target = parsing, With = with != null && File.Exists(parsing) ? with : null };
            }
            catch { return null; }
        }

        // A task's label: System.Title on the link, often an "@file,-id" resource string. Store apps' jump list items
        // (UWP JumpList API: Spotify's playlists) leave it empty and keep theirs in System.AppUserModel property 27
        static string Title(object o)
        {
            string s = Prop(o, new Guid("F29F85E0-4FF9-1068-AB91-08002B27B3D9"), 2); // PKEY_Title
            return string.IsNullOrEmpty(s) ? Prop(o, AppModel, 27) : s;
        }

        static readonly Guid AppModel = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"); // System.AppUserModel.*
        static readonly Guid ShellLinkClass = new Guid("00021401-0000-0000-C000-000000000046");

        static string Prop(object o, Guid fmtid, int pid)
        {
            var store = o as Native.IPropertyStore;
            if (store == null) return null;
            var key = new Native.PropKey { Fmtid = fmtid, Pid = pid };
            Native.PropVariant v;
            if (store.GetValue(ref key, out v) != 0) return null;
            try
            {
                if ((v.Vt != 31 && v.Vt != 8) || v.Ptr == IntPtr.Zero) return null; // VT_LPWSTR, VT_BSTR
                string s = Marshal.PtrToStringUni(v.Ptr);
                if (s.StartsWith("@"))
                {
                    var sb = new StringBuilder(512);
                    if (SHLoadIndirectString(s, sb, sb.Capacity, IntPtr.Zero) == 0) s = sb.ToString();
                }
                return s;
            }
            finally { Native.PropVariantClear(ref v); }
        }

        const uint SIGDN_PARSING = 0x80028000; // SIGDN_DESKTOPABSOLUTEPARSING

        static string Name(IShellItem si, uint sigdn)
        {
            IntPtr p;
            if (si.GetDisplayName(sigdn, out p) != 0 || p == IntPtr.Zero) return null;
            try { return Marshal.PtrToStringUni(p); } finally { Marshal.FreeCoTaskMem(p); }
        }

        static string PidlName(IntPtr pidl, uint sigdn)
        {
            IntPtr p;
            if (SHGetNameFromIDList(pidl, sigdn, out p) != 0 || p == IntPtr.Zero) return null;
            try { return Marshal.PtrToStringUni(p); } finally { Marshal.FreeCoTaskMem(p); }
        }

        // Runs an item as the signed-in user (Glass is admin): a task's program with its arguments, a document in its app
        public static void Run(JumpItem j)
        {
            const string Apps = @"shell:AppsFolder\";
            // A Store app's item with arguments (Spotify's playlists): CreateProcess can't run a shell: name, so a helper
            // running as you activates the app with them (Activate below; started with "--activate <file>")
            if (!string.IsNullOrEmpty(j.Args) && j.Target.StartsWith(Apps, StringComparison.OrdinalIgnoreCase))
            {
                try
                {
                    string file = Path.Combine(Path.GetTempPath(), "glass-activate-" + DateTime.UtcNow.Ticks + ".txt");
                    File.WriteAllText(file, j.Target.Substring(Apps.Length) + "\n" + j.Args); // (a file: arguments can hold quotes)
                    if (!Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--activate \"" + file + "\"")) File.Delete(file); // (the helper deletes it once read)
                }
                catch (Exception e) { Log.Write("jump list activate: " + e.GetType().Name); }
            }
            else if (!string.IsNullOrEmpty(j.Args)) Native.RunAsUser(j.Target, j.Args);
            else if (j.With != null) Native.RunAsUser(j.With, Native.Quote(j.Target));
            else Catalog.Open(j.Target);
        }

        // In the helper (normal user): "<AUMID>\n<arguments>" from the file, handed to the Store app the way the taskbar does
        public static void Activate(string file)
        {
            try
            {
                string text = File.ReadAllText(file);
                int cut = text.IndexOf('\n');
                if (cut <= 0) return;
                var m = (IApplicationActivationManager)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("45BA127D-10A8-46EA-8AB7-56EA9078943C")));
                uint pid;
                m.ActivateApplication(text.Substring(0, cut), text.Substring(cut + 1), 0, out pid); // AO_NONE
            }
            catch { } // (the app was removed: nothing to start)
            finally { try { File.Delete(file); } catch { } }
        }

        [ComImport, Guid("2e941141-7f97-4756-ba1d-9decde894a3d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IApplicationActivationManager
        {
            void ActivateApplication([MarshalAs(UnmanagedType.LPWStr)] string appUserModelId, [MarshalAs(UnmanagedType.LPWStr)] string arguments, int options, out uint processId);
        }

        // ---------------------------------------------------------- interop

        [DllImport("shlwapi.dll")] [return: MarshalAs(UnmanagedType.Interface)] static extern IStream SHCreateMemStream(byte[] init, int size);
        [DllImport("ole32.dll")] static extern int OleLoadFromStream(IStream s, ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object o);
        [DllImport("shlwapi.dll", CharSet = CharSet.Unicode)] static extern int SHLoadIndirectString(string src, StringBuilder buf, int size, IntPtr reserved);
        [DllImport("shell32.dll")] static extern int SHGetNameFromIDList(IntPtr pidl, uint sigdn, out IntPtr name);

        [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellLinkW
        {
            void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int cch, IntPtr fd, int flags);
            void GetIDList(out IntPtr pidl);
            void SetIDList(IntPtr pidl);
            void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder name, int cch);
            void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string name);
            void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder dir, int cch);
            void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string dir);
            void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int cch);
        }

        [ComImport, Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellItem
        {
            void BindToHandler(); void GetParent(); // unused slots
            [PreserveSig] int GetDisplayName(uint sigdn, out IntPtr name);
        }

        [ComImport, Guid("3c594f9f-9f30-47a1-979a-c9e83d3d0a06"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IApplicationDocumentLists
        {
            void SetAppID([MarshalAs(UnmanagedType.LPWStr)] string id);
            [PreserveSig] int GetList(int type, int want, ref Guid iid, out IObjectArray list);
        }

        [ComImport, Guid("92CA9DCD-5622-4bba-A805-5E9F541BD8C9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IObjectArray
        {
            void GetCount(out uint n);
            [PreserveSig] int GetAt(uint i, ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object o);
        }
    }
}
