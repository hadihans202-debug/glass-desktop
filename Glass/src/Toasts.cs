// Toasts.cs: what a notification does when it's clicked or one of its buttons is pressed, as Windows' own list does it
// (Seelen UI does the same: system_modules/notifications/application/windows/activation.rs).
// Read from the toast's XML in Windows' notification file: a link (slack://…) opens straight away; anything else goes to
// the app's own toast handler (its "ToastActivatorCLSID", from the registry, its Store manifest or its Start-menu
// shortcut) with the toast's arguments, so WhatsApp / Discord / Chrome open the right chat or page, and Answer / Decline
// do what they say. That call is made by a short-lived copy of Glass started as you ("Glass.exe --toast"): Glass runs as
// admin, and from an admin process Windows would start a second, admin copy of the app instead of reaching yours.
// The copy quits after 15 s whatever happens, so an app that never answers can't leave it behind or hold up Glass.
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Win32;

namespace Glass
{
    public class ToastButton { public string Text, Args, Activation, InputId, Hint; } // InputId/Hint: a reply box's Send button

    public class ToastInfo
    {
        public string Launch = "", Activation = "", Scenario = "";
        public readonly List<ToastButton> Buttons = new List<ToastButton>();
        public ToastButton Reply; // the reply box's Send button (with its box's id and placeholder), or null
        // calls, alarms and reminders stay up until you act (Windows keeps them up too)
        public bool Sticky { get { return Scenario == "incomingCall" || Scenario == "alarm" || Scenario == "reminder"; } }
    }

    public static class Toasts
    {
        // null when it can't be read (a Glass test banner, an old notification, the file busy)
        public static ToastInfo Read(uint id)
        {
            if (id == 0) return null;
            try { string xml = Photos.Payload(id); return xml == null ? null : Parse(xml); }
            catch (Exception e) { Log.Write("toast read: " + e.Message); return null; }
        }

        static readonly Regex Toast = new Regex(@"<toast\b([^>]*)>", RegexOptions.IgnoreCase), Action = new Regex(@"<action\b([^>]*?)/?>", RegexOptions.IgnoreCase),
            Input = new Regex(@"<input\b([^>]*?)/?>", RegexOptions.IgnoreCase),
            Attr = new Regex(@"([\w:-]+)\s*=\s*(?:""([^""]*)""|'([^']*)')");

        static Dictionary<string, string> Attrs(string s)
        {
            var d = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (Match m in Attr.Matches(s)) d[m.Groups[1].Value] = WebUtility.HtmlDecode(m.Groups[2].Success ? m.Groups[2].Value : m.Groups[3].Value);
            return d;
        }

        static string Get(Dictionary<string, string> d, string k) { string v; return d.TryGetValue(k, out v) ? v : ""; }

        public static ToastInfo Parse(string xml)
        {
            var info = new ToastInfo();
            Match t = Toast.Match(xml);
            if (!t.Success) return info;
            var a = Attrs(t.Groups[1].Value);
            info.Launch = Get(a, "launch");
            info.Activation = Get(a, "activationType");
            info.Scenario = Get(a, "scenario");
            foreach (Match m in Action.Matches(xml))
            {
                var b = Attrs(m.Groups[1].Value);
                string act = Get(b, "activationType");
                // A reply box's Send button: the banner's Reply asks for the text (the first text box only)
                string box = Get(b, "hint-inputId");
                if (box != "" && info.Reply == null && !act.Equals("system", StringComparison.OrdinalIgnoreCase))
                    foreach (Match i in Input.Matches(xml))
                    {
                        var input = Attrs(i.Groups[1].Value);
                        if (Get(input, "id") == box && Get(input, "type").Equals("text", StringComparison.OrdinalIgnoreCase))
                            info.Reply = new ToastButton { Text = Get(b, "content"), Args = Get(b, "arguments"), Activation = act, InputId = box, Hint = Get(input, "placeHolderContent") };
                    }
                // Left out: Windows' own snooze/dismiss (only Windows can do them), the Send button (above), right-click-menu entries
                if (act.Equals("system", StringComparison.OrdinalIgnoreCase) || box != "" || Get(b, "placement") == "contextMenu") continue;
                string text = Get(b, "content");
                if (text == "" || info.Buttons.Count == 3) continue;
                info.Buttons.Add(new ToastButton { Text = text, Args = Get(b, "arguments"), Activation = act });
            }
            return info;
        }

        // A link Windows itself would open for this toast: a scheme of 2+ letters (not a drive letter), no file or shell paths
        static readonly Regex Scheme = new Regex(@"^[a-zA-Z][a-zA-Z0-9+.\-]{1,31}:");
        public static bool SafeLink(string s)
        {
            if (string.IsNullOrEmpty(s) || s.IndexOf('"') >= 0 || !Scheme.IsMatch(s)) return false;
            string scheme = s.Substring(0, s.IndexOf(':')).ToLowerInvariant();
            return scheme != "file" && scheme != "shell" && scheme != "javascript" && scheme != "vbscript";
        }

        // A click on the notification: its own target, else the app as before (info: what the banner already read, or null)
        public static void Open(Note x) { Open(x, null); }
        public static void Open(Note x, ToastInfo info)
        {
            if (info == null) info = Read(x.Id);
            if (info == null || !Activate(x.Aumid, info.Launch, info.Activation)) OpenApp(x.Aumid);
        }

        // Whether a button can do what it says from here: a safe link, or an app whose toast handler is known
        // (a button that could only open the app is left off the banner)
        public static bool CanRun(string aumid, string args, string activation)
        {
            if (string.IsNullOrEmpty(args) || string.IsNullOrEmpty(aumid)) return false;
            if (activation.Equals("protocol", StringComparison.OrdinalIgnoreCase)) return SafeLink(args);
            return !string.IsNullOrEmpty(Handler(aumid));
        }

        static void OpenApp(string aumid) { if (!string.IsNullOrEmpty(aumid)) Catalog.Open("shell:AppsFolder\\" + aumid); }

        // false: nothing to do this way (no arguments)
        public static bool Activate(string aumid, string args, string activation)
        {
            if (string.IsNullOrEmpty(args) || string.IsNullOrEmpty(aumid)) return false;
            Native.AllowSetForegroundWindow(-1); // ASFW_ANY: the app may bring its window up (you just clicked, so Glass may allow it)
            if (activation.Equals("protocol", StringComparison.OrdinalIgnoreCase))
            {
                if (!SafeLink(args)) return false;
                Catalog.Open(args);
                return true;
            }
            string clsid = Handler(aumid);
            if (clsid == "") return false; // the app has no toast handler: the caller opens the app straight away
            string self = System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName;
            // (with the handler, the copy needn't look for it); false: it couldn't start, so the caller opens the app instead
            return Native.RunAsUser(self, "--toast " + B64(aumid) + " " + B64(args) + (clsid == null ? "" : " " + clsid));
        }

        // Sends a typed reply the way Windows does: the app's toast handler gets the Send button's arguments and the text
        // under the box's id. false: the app has no handler Glass can call (the caller opens the chat instead)
        public static bool Reply(string aumid, ToastButton send, string text)
        {
            if (send == null || string.IsNullOrEmpty(aumid) || string.IsNullOrEmpty(send.Args) || send.Activation.Equals("protocol", StringComparison.OrdinalIgnoreCase)) return false;
            string clsid = Handler(aumid);
            if (clsid == "") return false;
            Native.AllowSetForegroundWindow(-1);
            string self = System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName;
            string file = Path.Combine(Path.GetTempPath(), "glass-reply-" + Guid.NewGuid().ToString("N") + ".txt");
            try { File.WriteAllText(file, send.InputId + "\n" + text, new UTF8Encoding(false)); }
            catch (Exception e) { Log.Write("reply: " + e.GetType().Name); return false; } // (its message names the temp path)
            bool ran = Native.RunAsUser(self, "--toast " + B64(aumid) + " " + B64(send.Args) + " " + (clsid ?? "-") + " @" + B64(file));
            // (the --toast copy deletes it once read; gone within 20 s whatever happens)
            System.Threading.ThreadPool.QueueUserWorkItem(_ => { System.Threading.Thread.Sleep(ran ? 20000 : 0); try { File.Delete(file); } catch { } });
            return ran;
        }

        static string B64(string s) { return Convert.ToBase64String(Encoding.UTF8.GetBytes(s)); }
        static string Un64(string s) { return Encoding.UTF8.GetString(Convert.FromBase64String(s)); }

        // ---------------------------------------------------------- the "--toast" copy (running as you)

        [ComImport, Guid("53E31837-6600-4A81-9395-75CFFE746F94"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface INotificationActivationCallback
        {
            void Activate([MarshalAs(UnmanagedType.LPWStr)] string aumid, [MarshalAs(UnmanagedType.LPWStr)] string args, IntPtr data, int count);
        }

        // input64: a reply ("box id\ntext"), or null
        public static void Run(string aumid64, string args64, string clsid, string input64)
        {
            if (clsid == "-") clsid = null;
            var guard = new System.Threading.Thread(() => { System.Threading.Thread.Sleep(15000); Environment.Exit(0); }) { IsBackground = true };
            guard.Start();
            string aumid, args;
            try { aumid = Un64(aumid64); args = Un64(args64); } catch { return; }
            try
            {
                if (clsid == null) clsid = ActivatorClsid(aumid);
                if (clsid != null)
                {
                    var handler = (INotificationActivationCallback)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid(clsid)));
                    IntPtr data = IntPtr.Zero, key = IntPtr.Zero, value = IntPtr.Zero;
                    try
                    {
                        if (input64 != null) // NOTIFICATION_USER_INPUT_DATA[1] { Key, Value }
                        {
                            string input;
                            if (input64.StartsWith("@")) // (a file Glass wrote: the reply isn't on the command line)
                            {
                                string file = Un64(input64.Substring(1));
                                if (!Path.GetFileName(file).StartsWith("glass-reply-") || !string.Equals(Path.GetDirectoryName(file).TrimEnd('\\'), Path.GetTempPath().TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) return;
                                input = File.ReadAllText(file, Encoding.UTF8);
                                try { File.Delete(file); } catch { }
                            }
                            else input = Un64(input64);
                            int nl = input.IndexOf('\n');
                            key = Marshal.StringToCoTaskMemUni(input.Substring(0, nl));
                            value = Marshal.StringToCoTaskMemUni(input.Substring(nl + 1));
                            data = Marshal.AllocCoTaskMem(2 * IntPtr.Size);
                            Marshal.WriteIntPtr(data, 0, key);
                            Marshal.WriteIntPtr(data, IntPtr.Size, value);
                        }
                        handler.Activate(aumid, args, data, data == IntPtr.Zero ? 0 : 1);
                    }
                    finally
                    {
                        Marshal.ReleaseComObject(handler);
                        foreach (IntPtr p in new[] { data, key, value }) if (p != IntPtr.Zero) Marshal.FreeCoTaskMem(p);
                    }
                    return;
                }
            }
            catch { } // (the app's handler failed: open the app instead)
            try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", "\"shell:AppsFolder\\" + aumid + "\"")); } catch { }
        }

        static Dictionary<string, string> shortcuts; // Start-menu shortcuts: notification ID -> toast handler
        static DateTime indexed;
        static int indexing;
        static readonly Dictionary<string, string> registered = new Dictionary<string, string>(); // aumid -> Registered(), "" = none

        // The app's toast handler without holding up Glass: registry and Store manifest straight away (milliseconds), the
        // Start-menu shortcuts from an index built in the background (~1.5 s; again on a miss after 10 min, for apps
        // installed since). "" = none; null = not known yet (the index is still being built)
        public static string Handler(string aumid)
        {
            string clsid;
            lock (registered)
                if (!registered.TryGetValue(aumid, out clsid)) registered[aumid] = clsid = Registered(aumid) ?? "";
            if (clsid == "") clsid = null;
            if (clsid != null || aumid.IndexOf('!') > 0) return clsid ?? "";
            Dictionary<string, string> index = shortcuts;
            if (index != null && index.TryGetValue(aumid, out clsid)) return clsid;
            if (index == null || DateTime.UtcNow - indexed > TimeSpan.FromMinutes(10)) Index();
            return index == null ? null : "";
        }

        // Builds the shortcut index in the background (from Notify.Start, so the first banner already has its buttons)
        public static void Index()
        {
            if (System.Threading.Interlocked.Exchange(ref indexing, 1) != 0) return;
            lock (registered) registered.Clear(); // (apps installed since: read again)
            var t = new System.Threading.Thread(() => { shortcuts = ScanShortcuts(); indexed = DateTime.UtcNow; indexing = 0; }) { IsBackground = true, Priority = System.Threading.ThreadPriority.BelowNormal };
            t.SetApartmentState(System.Threading.ApartmentState.STA); // (shell property stores, as on Glass' own thread)
            t.Start();
        }

        // The app's toast handler: registered for its notification ID, in its Store manifest, or on its Start-menu shortcut
        public static string ActivatorClsid(string aumid)
        {
            string clsid = Registered(aumid);
            if (clsid != null || aumid.IndexOf('!') > 0) return clsid;
            ScanShortcuts().TryGetValue(aumid, out clsid);
            return clsid;
        }

        // Registered for its notification ID, or (a Store app) in its manifest; null: neither
        static string Registered(string aumid)
        {
            foreach (RegistryKey root in new[] { Registry.CurrentUser, Registry.LocalMachine })
                using (RegistryKey k = root.OpenSubKey(@"Software\Classes\AppUserModelId\" + aumid))
                {
                    string v = k == null ? null : k.GetValue("CustomActivator") as string;
                    if (!string.IsNullOrWhiteSpace(v)) return v.Trim().Trim('{', '}');
                }
            int bang = aumid.IndexOf('!');
            if (bang > 0)
            {
                string folder = PackageFolder(aumid.Substring(0, bang));
                string manifest = folder == null ? null : Path.Combine(folder, "AppxManifest.xml");
                try { return manifest != null && File.Exists(manifest) ? ManifestClsid(File.ReadAllText(manifest), aumid.Substring(bang + 1)) : null; }
                catch (IOException) { return null; } // (the app being updated)
            }
            return null;
        }

        // Every Start-menu shortcut that names a toast handler, by its notification ID
        static Dictionary<string, string> ScanShortcuts()
        {
            var found = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string dir in new[] { Environment.GetFolderPath(Environment.SpecialFolder.Programs), Environment.GetFolderPath(Environment.SpecialFolder.CommonPrograms) })
            {
                try
                {
                    if (!Directory.Exists(dir)) continue;
                    foreach (string lnk in Directory.EnumerateFiles(dir, "*.lnk", SearchOption.AllDirectories))
                    {
                        string id, clsid = ShortcutClsid(lnk, out id);
                        if (clsid != null && !found.ContainsKey(id)) found[id] = clsid;
                    }
                }
                catch (Exception e) { Log.Write("toast shortcuts: " + e.Message); } // (a folder it may not read)
            }
            return found;
        }

        // The ToastActivatorCLSID inside this app's <Application Id="…"> block of a Store manifest
        public static string ManifestClsid(string xml, string appId)
        {
            Match app = Regex.Match(xml, @"<Application\b[^>]*\bId=""" + Regex.Escape(appId) + @"""", RegexOptions.IgnoreCase);
            if (!app.Success) return null;
            int end = xml.IndexOf("</Application>", app.Index, StringComparison.OrdinalIgnoreCase);
            string block = end > 0 ? xml.Substring(app.Index, end - app.Index) : xml.Substring(app.Index);
            Match m = Regex.Match(block, @"ToastActivatorCLSID=""\{?([0-9a-fA-F-]{36})\}?""");
            return m.Success ? m.Groups[1].Value : null;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetPackagesByPackageFamily(string family, ref int count, IntPtr names, ref int bufferLength, IntPtr buffer);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetPackagePathByFullName(string fullName, ref int length, StringBuilder path);

        // Where a Store app is installed, from its family name (5319275A.WhatsAppDesktop_cv1g1gvanyjgm)
        public static string PackageFolder(string family)
        {
            int count = 0, len = 0;
            GetPackagesByPackageFamily(family, ref count, IntPtr.Zero, ref len, IntPtr.Zero);
            if (count <= 0 || len <= 0) return null;
            IntPtr names = Marshal.AllocHGlobal(count * IntPtr.Size), buf = Marshal.AllocHGlobal(len * 2);
            try
            {
                if (GetPackagesByPackageFamily(family, ref count, names, ref len, buf) != 0) return null;
                string full = Marshal.PtrToStringUni(Marshal.ReadIntPtr(names));
                int plen = 0;
                GetPackagePathByFullName(full, ref plen, null);
                if (plen <= 0) return null;
                var sb = new StringBuilder(plen);
                return GetPackagePathByFullName(full, ref plen, sb) == 0 ? sb.ToString() : null;
            }
            finally { Marshal.FreeHGlobal(names); Marshal.FreeHGlobal(buf); }
        }

        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern int SHGetPropertyStoreFromParsingName(string path, IntPtr bc, int flags, ref Guid iid, out Native.IPropertyStore store);
        static readonly Guid AppModel = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"); // System.AppUserModel.*

        // A shortcut's toast handler and notification ID (id), or null
        static string ShortcutClsid(string lnk, out string id)
        {
            id = null;
            Native.IPropertyStore store = null;
            try
            {
                Guid iid = typeof(Native.IPropertyStore).GUID;
                if (SHGetPropertyStoreFromParsingName(lnk, IntPtr.Zero, 0, ref iid, out store) != 0 || store == null) return null;
                var idKey = new Native.PropKey { Fmtid = AppModel, Pid = 5 }; // .ID
                Native.PropVariant v;
                if (store.GetValue(ref idKey, out v) != 0) return null;
                try { if (v.Vt == 31 && v.Ptr != IntPtr.Zero) id = Marshal.PtrToStringUni(v.Ptr); }
                finally { Native.PropVariantClear(ref v); }
                if (string.IsNullOrEmpty(id)) return null;
                var clsKey = new Native.PropKey { Fmtid = AppModel, Pid = 26 }; // .ToastActivatorCLSID
                if (store.GetValue(ref clsKey, out v) != 0) return null;
                try
                {
                    if (v.Vt != 72 || v.Ptr == IntPtr.Zero) return null; // VT_CLSID
                    var g = (Guid)Marshal.PtrToStructure(v.Ptr, typeof(Guid));
                    return g == Guid.Empty ? null : g.ToString();
                }
                finally { Native.PropVariantClear(ref v); }
            }
            catch { return null; }
            finally { if (store != null) Marshal.ReleaseComObject(store); }
        }

        // --shot self-check: toast XML read (link, buttons kept and left out, call stays up), links Glass will open,
        // a Store manifest's handler, and a Store app's folder found
        public static string Check()
        {
            var t = Parse("<toast launch=\"slack://channel?id=1&amp;team=2\" activationType=\"protocol\" scenario=\"incomingCall\"><visual/><actions>" +
                "<input id=\"r\" type=\"text\"/><action content=\"Answer\" arguments=\"call=1&amp;a=yes\" activationType=\"foreground\"/>" +
                "<action content=\"Send\" arguments=\"x\" hint-inputId=\"r\"/><action content=\"\" arguments=\"snooze\" activationType=\"system\"/>" +
                "<action content='Decline' arguments='call=1&amp;a=no'/></actions></toast>");
            bool parsed = t.Launch == "slack://channel?id=1&team=2" && t.Activation == "protocol" && t.Sticky && t.Buttons.Count == 2 &&
                t.Reply != null && t.Reply.Args == "x" && t.Reply.InputId == "r" &&
                t.Buttons[0].Text == "Answer" && t.Buttons[0].Args == "call=1&a=yes" && t.Buttons[1].Text == "Decline" && t.Buttons[1].Activation == "";
            bool links = SafeLink("slack://x") && SafeLink("https://a.b/c") && !SafeLink(@"C:\x.exe") && !SafeLink("file:///c:/x") && !SafeLink("shell:startup") && !SafeLink("a\"b:c") && !SafeLink("");
            bool manifest = ManifestClsid("<Application Id=\"Other\"><x ToastActivatorCLSID=\"11111111-1111-1111-1111-111111111111\"/></Application><Application Id=\"App\" x=\"1\"><e ToastActivatorCLSID=\"bebd6a5e-1b14-4a57-a195-c772d28b6d15\"/></Application>", "App") == "bebd6a5e-1b14-4a57-a195-c772d28b6d15";
            bool folder = PackageFolder("Microsoft.Windows.ShellExperienceHost_cw5n1h2txyewy") != null;
            return (parsed && links && manifest && folder ? "PASS" : "FAIL") + " notification actions: toast read, safe links, Store handler, Store folder";
        }
    }
}
