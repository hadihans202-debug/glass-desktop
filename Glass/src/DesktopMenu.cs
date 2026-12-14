// Desktop right-click, two ways:
// 1. Glass's own menu (setting "desktop_menu", on): a low-level mouse hook on its own thread sees a right-click on the
//    desktop's icon list but not on an icon (asked of the list with LVM_HITTEST), keeps it from Explorer and opens a
//    glass menu there. Shift+right-click, and any right-click on an icon, still gets Windows' menu. No hook at all while
//    a full-screen app or game is in front. New Folder / New File / Paste run in a short-lived copy started as you
//    ("Glass.exe --desktop <verb>", through Native.RunAsUser): Glass is admin, and what it made was owned by the
//    Administrators group. That copy then opens the new item's name for typing through the icon list (LVM_EDITLABEL). (No Sort By: that needs the desktop's shell view, which
//    this Windows build doesn't hand out, to admin or not: FindWindowSW(SWC_DESKTOP) gives nothing.)
// 2. Nilesoft Shell (imports\glass.nss) adds Glass items to Windows' own menu, each running "Glass.exe --do <verb>"
//    as you. That copy hands the verb to the running Glass through WM_COPYDATA to a message-only window and exits.
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Glass
{
    public static class DesktopMenu
    {
        const string Title = "GlassCommands";
        static HwndSource sink;

        [StructLayout(LayoutKind.Sequential)] struct CopyData { public IntPtr Data; public int Size; public IntPtr Ptr; }
        [DllImport("user32.dll")] static extern IntPtr SendMessageTimeout(IntPtr h, int msg, IntPtr w, ref CopyData l, int flags, int timeout, out IntPtr result);

        // In the running Glass
        public static void Start()
        {
            WhatsNew.Start(); // (what's new after an update, or the first-run cards: shown later, when the desktop is calm)
            sink = new HwndSource(new HwndSourceParameters(Title) { ParentWindow = new IntPtr(-3) }); // message-only
            Native.ChangeWindowMessageFilterEx(sink.Handle, 0x4A, 1, IntPtr.Zero); // WM_COPYDATA from the (not elevated) Explorer side
            sink.AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
            {
                if (msg != 0x4A) return IntPtr.Zero;
                var cd = (CopyData)Marshal.PtrToStructure(l, typeof(CopyData));
                string verb = cd.Size > 0 && cd.Size <= 64 ? Marshal.PtrToStringUni(cd.Ptr, cd.Size / 2) : "";
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => Do(verb))); // after the sender is let go
                handled = true;
                return new IntPtr(1);
            });
            StartHook();
        }

        // ---------------------------------------------------------- the hook (its own thread: input never waits on the UI)

        delegate IntPtr HookProc(int code, IntPtr w, IntPtr l);
        [StructLayout(LayoutKind.Sequential)] struct HookInfo { public POINT Pt; public int Data, Flags, Time; public IntPtr Extra; }
        [StructLayout(LayoutKind.Sequential)] struct Msg { public IntPtr Hwnd; public int Message; public IntPtr W, L; public int Time; public POINT Pt; }
        [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, HookProc proc, IntPtr module, int thread);
        [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr hook);
        [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern int GetMessage(out Msg m, IntPtr h, int min, int max);
        [DllImport("user32.dll")] static extern bool PeekMessage(out Msg m, IntPtr h, int min, int max, int remove);
        [DllImport("user32.dll")] static extern bool PostThreadMessage(int thread, int msg, IntPtr w, IntPtr l);
        [DllImport("kernel32.dll")] static extern int GetCurrentThreadId();
        [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string name);
        [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
        [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
        [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h, ref POINT p);
        [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(int access, bool inherit, int pid);
        [DllImport("kernel32.dll")] static extern IntPtr VirtualAllocEx(IntPtr process, IntPtr at, IntPtr size, int type, int protect);
        [DllImport("kernel32.dll")] static extern bool VirtualFreeEx(IntPtr process, IntPtr at, IntPtr size, int type);
        [DllImport("kernel32.dll")] static extern bool WriteProcessMemory(IntPtr process, IntPtr at, int[] data, IntPtr size, out IntPtr written);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        const int On = 0x8001, Off = 0x8002; // (WM_APP + n, posted to the hook thread)
        static HookProc proc; // (kept alive while hooked)
        static IntPtr hook, explorer, remote;
        static int hookThread, explorerPid;
        static volatile bool hooked, swallowUp, menuOpen;

        static void StartHook()
        {
            var t = new Thread(() =>
            {
                Msg m;
                PeekMessage(out m, IntPtr.Zero, 0, 0, 0); // (the thread's queue, before anyone posts to it)
                hookThread = GetCurrentThreadId();
                proc = Callback;
                while (GetMessage(out m, IntPtr.Zero, 0, 0) > 0)
                {
                    if (m.Message == On && hook == IntPtr.Zero) hook = SetWindowsHookEx(14, proc, GetModuleHandle(null), 0); // WH_MOUSE_LL
                    else if (m.Message == Off && hook != IntPtr.Zero) { UnhookWindowsHookEx(hook); hook = IntPtr.Zero; }
                    hooked = hook != IntPtr.Zero;
                }
            }) { IsBackground = true, Name = "desktop menu" };
            t.Start();
            // Hooked only while nothing full-screen is in front (a game sees no hook in its mouse path at all)
            var check = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            check.Tick += (s, e) =>
            {
                bool want = Settings.On("desktop_menu", true) && !Glass.Focus.Fullscreen() && Glass.Focus.GameHold() == null;
                if (want != hooked && hookThread != 0) PostThreadMessage(hookThread, want ? On : Off, IntPtr.Zero, IntPtr.Zero);
            };
            check.Start();
        }

        // Only right-clicks are looked at; everything else passes straight on
        static IntPtr Callback(int code, IntPtr w, IntPtr l)
        {
            if (code >= 0)
            {
                int msg = w.ToInt32();
                if (msg == 0x204 || msg == 0x205 || (menuOpen && (msg == 0x201 || msg == 0x207))) // R down / up; L / M down while the menu is up
                {
                    var info = (HookInfo)Marshal.PtrToStructure(l, typeof(HookInfo));
                    POINT pt = info.Pt;
                    if (msg == 0x204 && (Native.GetAsyncKeyState(0x10) & 0x8000) == 0 && OnEmptyDesktop(pt)) { swallowUp = true; return new IntPtr(1); }
                    if (msg == 0x205 && swallowUp)
                    {
                        swallowUp = false;
                        App.Wpf.Dispatcher.BeginInvoke(new Action(() => Open(pt)));
                        return new IntPtr(1);
                    }
                    if (msg != 0x205 && menuOpen) App.Wpf.Dispatcher.BeginInvoke(new Action(() => GlassMenu.CloseUnless(pt))); // (a click elsewhere closes it, active or not)
                }
            }
            return CallNextHookEx(hook, code, w, l);
        }

        // The desktop's icon list (SysListView32 in SHELLDLL_DefView in Progman / WorkerW), at a spot with no icon
        static bool OnEmptyDesktop(POINT pt)
        {
            IntPtr list = WindowFromPoint(pt);
            if (Native.ClassOf(list) != "SysListView32") return false;
            IntPtr view = GetParent(list);
            if (Native.ClassOf(view) != "SHELLDLL_DefView") return false;
            string top = Native.ClassOf(GetParent(view));
            return (top == "Progman" || top == "WorkerW") && HitItem(list, pt) == -1;
        }

        // LVM_HITTEST: the icon under pt, -1 for none, -2 if Explorer couldn't say (then Windows' menu shows, as before).
        // Its LVHITTESTINFO has to sit in Explorer's memory: 24 bytes, allocated once per Explorer process.
        static int HitItem(IntPtr list, POINT screen)
        {
            int pid;
            Native.GetWindowThreadProcessId(list, out pid);
            if (pid != explorerPid)
            {
                if (explorer != IntPtr.Zero) { if (remote != IntPtr.Zero) VirtualFreeEx(explorer, remote, IntPtr.Zero, 0x8000); CloseHandle(explorer); }
                explorerPid = pid;
                explorer = OpenProcess(0x8 | 0x20, false, pid); // PROCESS_VM_OPERATION | PROCESS_VM_WRITE
                remote = explorer == IntPtr.Zero ? IntPtr.Zero : VirtualAllocEx(explorer, IntPtr.Zero, new IntPtr(64), 0x3000, 4); // MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE
            }
            if (remote == IntPtr.Zero) return -2;
            POINT c = screen;
            ScreenToClient(list, ref c);
            IntPtr written, r;
            if (!WriteProcessMemory(explorer, remote, new[] { c.X, c.Y, 0, -1, 0, 0 }, new IntPtr(24), out written)) return -2; // pt, flags, iItem, iSubItem, iGroup
            if (Native.SendMessageTimeout(list, 0x1012, IntPtr.Zero, remote, 2, 80, out r) == IntPtr.Zero) return -2; // LVM_HITTEST, SMTO_ABORTIFHUNG
            return r.ToInt32();
        }

        // ---------------------------------------------------------- the menu

        // What's new "Try it": the menu where the mouse is
        public static void Demo() { POINT p; Native.GetCursorPos(out p); Open(p); }

        static void Open(POINT p)
        {
            if (Glass.Focus.GameHold() != null) return;
            double dpi = App.SystemDpi;
            var make = new List<GlassMenu.Row>
            {
                new GlassMenu.Row("New Folder", () => AsUser("newfolder")) { Icon = Glyph("\uE8F4") },
                new GlassMenu.Row("New File", () => AsUser("newfile")) { Icon = Glyph("\uE8A5") },
            };
            bool files = false;
            try { files = Clipboard.ContainsFileDropList(); } catch { } // (another app can hold the clipboard)
            if (files) make.Add(new GlassMenu.Row("Paste", () =>
            {
                int n = 0, move = 0;
                try { n = Clipboard.GetFileDropList().Count; var fx = Clipboard.GetData("Preferred DropEffect") as MemoryStream; if (fx != null && fx.Length >= 4) { var b = new byte[4]; fx.Read(b, 0, 4); move = BitConverter.ToInt32(b, 0) & 2; } } catch { }
                AsUser("paste");
                if (n > 0) Confirmations.Show(move != 0 ? "moved" : "copied", "\uE77F", n, k => (move != 0 ? "Moving " : "Copying ") + Confirmations.Items(k) + " to the desktop", null); // (said as it starts: the helper copies)
            }) { Icon = Glyph("\uE77F") });
            var rows = new List<GlassMenu.Row>
            {
                GlassMenu.Row.Buttons(make),
                GlassMenu.Row.Line,
                new GlassMenu.Row("Change Wallpaper…", () => Do("wallpaper")) { Icon = Glyph("\uE91B") },
                new GlassMenu.Row("Clean Up", () => Do("cleanup")) { Icon = Glyph("\uE8A9") },
                GlassMenu.Row.Line,
                new GlassMenu.Row("Edit Widgets…", () => Do("widgets")) { Icon = Glyph("\uECA5") },
                new GlassMenu.Row("Display Settings…", () => Catalog.Open("ms-settings:display")) { Icon = Glyph("\uE7F4") },
                new GlassMenu.Row("Glass Settings…", () => SettingsWindow.Open()) { Icon = Glyph("\uE713") },
            };
            menuOpen = true;
            Action closed = null;
            closed = () => { GlassMenu.MenuClosed -= closed; menuOpen = false; }; // (a Dock menu open then isn't ours: the hook stays quiet)
            GlassMenu.Show(rows, new Point(p.X / dpi, p.Y / dpi), false, true);
            GlassMenu.MenuClosed += closed;
        }

        // A Segoe Fluent icon as a picture for a menu row, in the menu's text colour
        static ImageSource Glyph(string g)
        {
            var text = new FormattedText(g, System.Globalization.CultureInfo.InvariantCulture, FlowDirection.LeftToRight, new Typeface("Segoe Fluent Icons, Segoe MDL2 Assets"), 16, Theme.Primary, 1.0);
            return new DrawingImage(new GeometryDrawing(Theme.Primary, null, text.BuildGeometry(new Point(0, 0))));
        }

        static IntPtr DesktopList()
        {
            IntPtr list = IntPtr.Zero;
            Native.EnumWindows((w, l) =>
            {
                string c = Native.ClassOf(w);
                if (c != "Progman" && c != "WorkerW") return true; // (an old-style file dialog has the same list view)
                IntPtr view = Native.FindWindowEx(w, IntPtr.Zero, "SHELLDLL_DefView", null);
                if (view != IntPtr.Zero) { list = Native.FindWindowEx(view, IntPtr.Zero, "SysListView32", null); return false; }
                return true;
            }, IntPtr.Zero);
            return list;
        }

        // The helper copy, started as you (not admin): what it makes is yours. Glass hands the desktop the front first,
        // while its menu still has it, so the name typed next goes to the desktop
        static void AsUser(string verb)
        {
            IntPtr list = DesktopList();
            if (list != IntPtr.Zero) Native.SetForegroundWindow(GetAncestor(list, 2));
            if (!Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--desktop " + verb)) Log.Write("desktop menu: couldn't start the helper for " + verb);
        }

        // (in the helper) "New folder", "New folder (2)"... on the desktop, then its name opens for typing, as Explorer's New does
        static void Make(bool folder)
        {
            string desk = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), name = folder ? "New folder" : "New Text Document", ext = folder ? "" : ".txt";
            string path = Path.Combine(desk, name + ext);
            for (int n = 2; File.Exists(path) || Directory.Exists(path); n++) path = Path.Combine(desk, name + " (" + n + ")" + ext);
            if (folder) Directory.CreateDirectory(path); else File.WriteAllBytes(path, new byte[0]);
            IntPtr list = DesktopList();
            if (list == IntPtr.Zero) return;
            string label = folder ? Path.GetFileName(path) : Path.GetFileNameWithoutExtension(path); // (the icon list hides known extensions)
            string full = Path.GetFileName(path);
            EditLabel(list, label, full); // (the helper waits for it, then quits)
        }
        [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, int flags);

        // The desktop's icon list shows the new item a moment after it's made: find it by its label, then start the rename
        static void EditLabel(IntPtr list, string label, string full)
        {
            int pid;
            Native.GetWindowThreadProcessId(list, out pid);
            IntPtr process = OpenProcess(0x8 | 0x20, false, pid);
            if (process == IntPtr.Zero) return;
            IntPtr at = VirtualAllocEx(process, IntPtr.Zero, new IntPtr(1024), 0x3000, 4);
            try
            {
                for (int tries = 0; tries < 25 && at != IntPtr.Zero; tries++)
                {
                    Thread.Sleep(80);
                    foreach (string text in new[] { label, full })
                    {
                        // LVFINDINFOW (x64): flags, psz, lParam, pt, vkDirection; the text itself 64 bytes in
                        IntPtr textAt = new IntPtr(at.ToInt64() + 64), written, r;
                        long p = textAt.ToInt64();
                        var info = new[] { 2, 0, (int)p, (int)(p >> 32), 0, 0, 0, 0, 0, 0 }; // LVFI_STRING
                        var chars = (text + "\0").ToCharArray();
                        var packed = new int[(chars.Length + 1) / 2];
                        for (int c = 0; c < chars.Length; c++) packed[c / 2] |= chars[c] << (c % 2 * 16);
                        if (!WriteProcessMemory(process, at, info, new IntPtr(40), out written) || !WriteProcessMemory(process, textAt, packed, new IntPtr(packed.Length * 4), out written)) return;
                        if (Native.SendMessageTimeout(list, 0x1053, new IntPtr(-1), at, 2, 300, out r) == IntPtr.Zero || r.ToInt64() < 0) continue; // LVM_FINDITEMW
                        Native.SendMessageTimeout(list, 0x1076, r, IntPtr.Zero, 2, 300, out r); // LVM_EDITLABELW
                        return;
                    }
                }
            }
            finally { if (at != IntPtr.Zero) VirtualFreeEx(process, at, IntPtr.Zero, 0x8000); CloseHandle(process); }
        }

        // (in the helper) Files copied (or cut) in Explorer land on the desktop (a name that's taken gets a new one), with
        // Windows' own progress and Undo
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct FileOp { public IntPtr Hwnd; public int Func; public string From, To; public short Flags; public bool Aborted; public IntPtr Names; public string Title; }
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern int SHFileOperation(ref FileOp op);
        static void Paste()
        {
            var files = Clipboard.GetFileDropList();
            if (files.Count == 0) return;
            bool move = false;
            var effect = Clipboard.GetData("Preferred DropEffect") as MemoryStream;
            if (effect != null && effect.Length >= 4) { var b = new byte[4]; effect.Read(b, 0, 4); move = (BitConverter.ToInt32(b, 0) & 2) != 0; }
            var from = new System.Text.StringBuilder();
            foreach (string f in files) from.Append(f).Append('\0');
            string desk = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
            var op = new FileOp { Func = move ? 1 : 2, From = from.Append('\0').ToString(), To = desk + "\0\0", Flags = 0x40 | 0x8 }; // FO_MOVE / FO_COPY, FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION
            if (SHFileOperation(ref op) == 0 && move && !op.Aborted) try { Clipboard.Clear(); } catch { } // (cut and pasted: like Explorer)
        }

        // "Glass.exe --desktop <verb>": the helper (newfolder, newfile, paste, probe), or "check", the self-check (writes
        // desktop-check.txt by the exe; no names or paths)
        public static void Shell(string verb)
        {
            try
            {
                switch (verb)
                {
                    case "newfolder": Make(true); break;
                    case "newfile": Make(false); break;
                    case "paste": Paste(); break;
                    case "probe": File.WriteAllBytes(ProbePath, new byte[0]); break; // (check: made by a helper, whose is it?)
                    default:
                        if (verb.StartsWith("untrash|")) Confirmations.Untrash(verb.Substring(8)); // (a confirmation's Undo)
                        else if (verb.StartsWith("leakprobe|") && Environment.GetEnvironmentVariable("GLASS_LEAKPROBE") != null) LeakProbe.Run(verb.Substring(10));
                        else if (verb.StartsWith("pair2|") && Environment.GetEnvironmentVariable("GLASS_LEAKPROBE") != null) LeakProbe.Pair2(verb.Substring(6), 15);
                        else if (verb.StartsWith("pair|") && Environment.GetEnvironmentVariable("GLASS_LEAKPROBE") != null) LeakProbe.Pair(verb.Substring(5), 15);
                        else if (verb.StartsWith("presents|") && Environment.GetEnvironmentVariable("GLASS_LEAKPROBE") != null) { int secs; if (!int.TryParse(Environment.GetEnvironmentVariable("GLASS_PRESENTS_SECS"), out secs)) secs = 45; LeakProbe.Presents(verb.Substring(9), secs); } // (which glass operation grows GPU memory: LeakProbe.cs, off screen)
                        else if (verb.StartsWith("barshots|")) File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "barshots.txt"), MenuBar.BarShots(verb.Substring(9))); // (pictures of the bar, off screen)
                        else if (verb.StartsWith("login|")) { string[] p = verb.Split('|'); if (p.Length == 3) AppMenu.Shortcut(p[1], p[2], Environment.GetFolderPath(Environment.SpecialFolder.Startup)); } // (Open at Login: the shortcut is yours)
                        break;
                    case "check": File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "desktop-check.txt"), Check() + Environment.NewLine + OwnerCheck() + Environment.NewLine + Confirmations.Check() + Environment.NewLine + WhatsNew.Check() + Environment.NewLine + GlassWindow.MorphCheck() + Environment.NewLine + MinimizeFx.Check() + Environment.NewLine + Glass.Windows.TrayShowCheck() + Environment.NewLine + TrayService.ShownCheck() + Environment.NewLine + Dock.TrayHiddenCheck() + Environment.NewLine + Dock.FixedCheck() + Environment.NewLine + Notify.PauseCheck() + Environment.NewLine + MenuBar.StatusModeCheck() + Environment.NewLine + GlassColours.GlideCheck() + Environment.NewLine + Native.FullscreenCheck() + Environment.NewLine + ((GlassMenu.Check() ?? "PASS") + " glass menus: pages, keys, and the one reused window")); break;
                }
            }
            catch (Exception e) { Log.Write("desktop " + verb.Split('|')[0] + ": " + e.GetType().Name); } // (no paths or app names in the log)
        }

        // Open at Login for an app (its shell parsing name and display name): a Startup-folder shortcut made as you; off: removed
        public static string LoginShortcut(string name)
        {
            return string.IsNullOrEmpty(name) ? null : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Startup), string.Concat(name.Split(Path.GetInvalidFileNameChars())).Trim() + ".lnk");
        }
        public static void OpenAtLogin(string parsing, string name, bool on)
        {
            string lnk = LoginShortcut(name);
            if (lnk == null || string.IsNullOrEmpty(parsing)) return;
            if (!on) { try { File.Delete(lnk); } catch (Exception e) { Log.Write("open at login: " + e.GetType().Name); } return; }
            if (parsing.Contains("|") || name.Contains("|") || name.Contains("\"")) return;
            Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--desktop \"login|" + parsing + "|" + name + "\"");
        }

        static string ProbePath { get { return Path.Combine(Path.GetTempPath(), "glass-owner-check.tmp"); } }

        // A file made the way New / Paste make them (the helper, started through RunAsUser) must belong to you, not to the
        // Administrators group; the probe file is deleted after
        static string OwnerCheck()
        {
            string path = ProbePath;
            try { File.Delete(path); } catch { }
            if (!Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--desktop probe")) return "FAIL desktop menu: the helper didn't start";
            for (int i = 0; i < 50 && !File.Exists(path); i++) Thread.Sleep(100);
            if (!File.Exists(path)) return "FAIL desktop menu: the helper made nothing in 5 s";
            Thread.Sleep(200);
            try
            {
                var owner = (System.Security.Principal.SecurityIdentifier)File.GetAccessControl(path).GetOwner(typeof(System.Security.Principal.SecurityIdentifier));
                var me = System.Security.Principal.WindowsIdentity.GetCurrent().User;
                bool admins = owner.IsWellKnown(System.Security.Principal.WellKnownSidType.BuiltinAdministratorsSid);
                return (owner == me ? "PASS" : "FAIL") + " desktop menu: what the helper makes is owned by " + (owner == me ? "you" : admins ? "the Administrators group" : "someone else");
            }
            finally { try { File.Delete(path); } catch { } }
        }

        [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr process, IntPtr at, int[] data, IntPtr size, out IntPtr read);
        [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
        [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);

        // Self-check of the hook's hit test: the spot of the desktop's first icon must hit it, and a spot with no icon -1
        static string Check()
        {
            IntPtr list = DesktopList();
            if (list == IntPtr.Zero) return "FAIL desktop menu: no desktop icon list";
            IntPtr count;
            Native.SendMessageTimeout(list, 0x1004, IntPtr.Zero, IntPtr.Zero, 2, 500, out count); // LVM_GETITEMCOUNT
            int pid;
            Native.GetWindowThreadProcessId(list, out pid);
            bool admin = new System.Security.Principal.WindowsPrincipal(System.Security.Principal.WindowsIdentity.GetCurrent()).IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator);
            var lines = new List<string> { "icons on the desktop: " + count.ToInt32() + "; this copy runs as admin: " + admin };
            RECT client;
            GetClientRect(list, out client);
            // an empty spot: the first 24 x 24 grid cell from the bottom right that hits nothing
            POINT empty = new POINT();
            int hit = 0;
            for (int y = client.Bottom - 12; y > client.Bottom / 2 && hit != -1; y -= 24)
                for (int x = client.Right - 12; x > client.Right / 2 && hit != -1; x -= 24)
                {
                    empty = new POINT { X = x, Y = y };
                    ClientToScreen(list, ref empty);
                    hit = HitItem(list, empty);
                }
            lines.Add((hit == -1 ? "PASS" : "FAIL") + " desktop menu: an empty spot hits no icon (" + hit + ")");
            if (count.ToInt32() > 0)
            {
                IntPtr process = OpenProcess(0x8 | 0x10 | 0x20, false, pid), at = VirtualAllocEx(process, IntPtr.Zero, new IntPtr(16), 0x3000, 4), r, read;
                var xy = new int[2];
                Native.SendMessageTimeout(list, 0x1010, IntPtr.Zero, at, 2, 500, out r); // LVM_GETITEMPOSITION of icon 0
                ReadProcessMemory(process, at, xy, new IntPtr(8), out read);
                VirtualFreeEx(process, at, IntPtr.Zero, 0x8000);
                CloseHandle(process);
                var spot = new POINT { X = xy[0] + 20, Y = xy[1] + 20 };
                ClientToScreen(list, ref spot);
                int h0 = HitItem(list, spot);
                lines.Add((h0 == 0 ? "PASS" : "FAIL") + " desktop menu: the first icon's spot hits it (" + h0 + ")");
            }
            return string.Join(Environment.NewLine, lines);
        }

        // In the "--do" copy: hand the verb over and quit (nothing happens if Glass isn't running)
        public static void Send(string verb)
        {
            IntPtr target = Native.FindWindowEx(new IntPtr(-3), IntPtr.Zero, null, Title);
            if (target == IntPtr.Zero) return;
            int pid; Native.GetWindowThreadProcessId(target, out pid);
            Native.AllowSetForegroundWindow(pid); // Explorer started us from a click, so Glass may take the front
            var cd = new CopyData { Size = verb.Length * 2, Ptr = Marshal.StringToHGlobalUni(verb) };
            try { IntPtr r; SendMessageTimeout(target, 0x4A, IntPtr.Zero, ref cd, 2, 3000, out r); } // SMTO_ABORTIFHUNG
            finally { Marshal.FreeHGlobal(cd.Ptr); }
        }

        static void Do(string verb)
        {
            if (Glass.Focus.GameHold() != null) return; // (another program could open Glass windows over a game)
            try
            {
                switch (verb)
                {
                    case "widgets": WidgetGallery.Open(); break;
                    case "wallpaper": Wallpaper(); break;
                    case "cleanup": Arrange(); break;
                    case "desktop": ShowDesktop.Toggle(); break;
                    case "spotlight": App.Spotlight.Toggle(); break;
                    case "apps": App.Launchpad.Toggle(); break;
                    case "settings": LogoMenu.Open(); break;
                } // anything else: ignored
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Wallpaper Engine (Steam app 431960) if installed (starting it again opens its window), else Windows' background page
        static void Wallpaper()
        {
            string dir = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 431960", "InstallLocation", null) as string;
            string exe = dir == null ? null : System.IO.Path.Combine(dir, "wallpaper32.exe");
            Catalog.Open(exe != null && System.IO.File.Exists(exe) ? exe : "ms-settings:personalization-background");
        }

        // Clean Up: the desktop's icon list arranges itself (LVM_ARRANGE, LVA_DEFAULT)
        static void Arrange()
        {
            IntPtr list = DesktopList(), r;
            if (list != IntPtr.Zero) Native.SendMessageTimeout(list, 0x1016, IntPtr.Zero, IntPtr.Zero, 2, 500, out r);
        }
    }
}
