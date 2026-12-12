// Tray icons for the menu bar. Apps add their tray icons by sending WM_COPYDATA to the first window of class
// "Shell_TrayWnd". Glass creates one (kept above Explorer's in Z-order), copies each icon, and passes every
// message on to Explorer's own tray unchanged, so Explorer keeps working as before. Clicking an icon in the
// menu bar sends the app the same callback message Explorer would.
// Runs on its own thread with its own message loop: a busy UI thread never delays other apps.
// If Glass quits or crashes, the window is gone and apps reach Explorer directly again.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;

namespace Glass
{
    public class TrayIcon
    {
        public IntPtr Hwnd;
        public uint Id, Callback, Version;
        public Guid Guid;
        public BitmapSource Image;
        public string Tip = "";
        public bool Hidden;
        public bool ShowTip = true; // NIF_SHOWTIP: the standard tooltip (version 4 apps without it draw their own card on hover)
        public int Pid;
        public string Exe; // full path of the app that owns it
        internal BitmapSource Shown, ShownFrom; internal bool ShownLight; // Image as the bar shows it (TrayService.ForBar)
        public string Key { get { return Guid != Guid.Empty ? Guid.ToString() : Hwnd.ToInt64() + ":" + Id; } }
    }

    public static class TrayService
    {
        public static readonly List<TrayIcon> Icons = new List<TrayIcon>(); // UI thread only
        public static event Action Changed;
        static IntPtr window;
        static WndProc proc; // kept alive: Windows calls it
        static Thread thread;
        static readonly int Self = Native.Pid;

        delegate IntPtr WndProc(IntPtr h, int msg, IntPtr w, IntPtr l);

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct WNDCLASSEX { public int cbSize, style; public WndProc lpfnWndProc; public int cbClsExtra, cbWndExtra; public IntPtr hInstance, hIcon, hCursor, hbrBackground; public string lpszMenuName, lpszClassName; public IntPtr hIconSm; }
        [StructLayout(LayoutKind.Sequential)] struct COPYDATASTRUCT { public IntPtr dwData; public int cbData; public IntPtr lpData; }
        // An app's SHAppBarMessage (WM_COPYDATA 0) and Shell_NotifyIconGetRect (WM_COPYDATA 3), as Explorer receives them
        [StructLayout(LayoutKind.Sequential)] struct APPBARDATAV2 { public int cbSize; public uint hWnd, uCallbackMessage, uEdge; public RECT rc; public long lParam; }
        [StructLayout(LayoutKind.Sequential)] struct APPBARMSGDATAV3 { public APPBARDATAV2 abd; public int dwMessage, pad1; public long hSharedMemory; public int dwSourceProcessId, pad2; }
        [StructLayout(LayoutKind.Sequential)] struct WINNOTIFYICONIDENTIFIER { public int dwMagic, dwMessage, cbSize, pad; public uint hWnd, uID; public Guid guidItem; }
        [DllImport("shlwapi.dll")] static extern IntPtr SHLockShared(IntPtr h, uint pid);
        [DllImport("shlwapi.dll")] static extern bool SHUnlockShared(IntPtr p);
        [DllImport("user32.dll")] static extern bool SendNotifyMessage(IntPtr h, int msg, IntPtr w, IntPtr l);
        [StructLayout(LayoutKind.Sequential)] struct MSG { public IntPtr hwnd; public int message; public IntPtr wParam, lParam; public int time; public POINT pt; }

        // What Shell_NotifyIcon sends (same layout from 32- and 64-bit apps: handles travel as 32-bit values)
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct TRAYDATA
        {
            public int Signature, Message;
            public int cbSize; public uint hWnd, uID, uFlags, uCallbackMessage, hIcon;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string szTip;
            public int dwState, dwStateMask;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string szInfo;
            public uint uVersion;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string szInfoTitle;
            public int dwInfoFlags; public Guid guidItem; public uint hBalloonIcon;
        }

        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern ushort RegisterClassEx(ref WNDCLASSEX c);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowEx(int ex, string cls, string name, int style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);
        [DllImport("user32.dll")] static extern IntPtr DefWindowProc(IntPtr h, int msg, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern int GetMessage(out MSG m, IntPtr h, int min, int max);
        [DllImport("user32.dll")] static extern bool TranslateMessage(ref MSG m);
        [DllImport("user32.dll")] static extern IntPtr DispatchMessage(ref MSG m);
        [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);
        [DllImport("user32.dll")] static extern void PostQuitMessage(int code);
        [DllImport("user32.dll")] static extern IntPtr SendMessageTimeout(IntPtr h, int msg, IntPtr w, IntPtr l, int flags, int timeout, out IntPtr result);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int RegisterWindowMessage(string s);
        [DllImport("user32.dll")] static extern IntPtr CopyIcon(IntPtr h);
        [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr h);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);

        public static void Start()
        {
            if (thread != null) return;
            thread = new Thread(Loop) { IsBackground = true, Name = "Glass tray" };
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();
            // Every 2 s: stay in front of Explorer's tray (even when its taskbar is visible), and drop icons of
            // apps that ended without removing them
            var keep = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            keep.Tick += (s, e) =>
            {
                KeepOnTop();
                if (Icons.RemoveAll(i => !Native.IsWindow(i.Hwnd)) > 0 && Changed != null) Changed();
            };
            keep.Start();
        }

        public static void Stop()
        {
            IntPtr h = window;
            if (h != IntPtr.Zero) Native.PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE -> destroyed on its thread
        }

        static void Loop()
        {
            try
            {
                proc = Proc;
                var wc = new WNDCLASSEX { cbSize = Marshal.SizeOf(typeof(WNDCLASSEX)), lpfnWndProc = proc, hInstance = GetModuleHandle(null), lpszClassName = "Shell_TrayWnd" };
                if (RegisterClassEx(ref wc) == 0) { Log.Write("tray: class not registered " + Marshal.GetLastWin32Error()); return; }
                // WS_POPUP, topmost tool window of no size: never seen, never takes clicks
                window = CreateWindowEx(Native.WS_EX_TOOLWINDOW | Native.WS_EX_TOPMOST, "Shell_TrayWnd", "", unchecked((int)0x80000000), 0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, wc.hInstance, IntPtr.Zero);
                if (window == IntPtr.Zero) { Log.Write("tray: window not created"); return; }
                // Glass runs as admin; apps add their icons from normal (lower) rights, which Windows blocks unless this
                // window lets that one message in. Nothing else from other apps is accepted, and nothing is answered
                // except Explorer's own reply passed back.
                Native.ChangeWindowMessageFilterEx(window, 0x4A, 1, IntPtr.Zero); // WM_COPYDATA, MSGFLT_ALLOW
                KeepOnTop();
                // Every app re-adds its icons when Explorer's tray "restarts"; that's how the current ones arrive
                Native.PostMessage(new IntPtr(0xFFFF), RegisterWindowMessage("TaskbarCreated"), IntPtr.Zero, IntPtr.Zero);
                MSG m;
                while (GetMessage(out m, IntPtr.Zero, 0, 0) > 0) { TranslateMessage(ref m); DispatchMessage(ref m); }
            }
            catch (Exception e) { Log.Write(e); }
            window = IntPtr.Zero;
        }

        // Runs work that must reach Explorer's own tray, not ours: Glass's app bar calls (the menu bar's strip) made
        // through our tray didn't take effect (12-03). Ours steps behind Explorer's for that moment, then comes back.
        public static void Aside(Action work)
        {
            if (window != IntPtr.Zero) Native.SetWindowPos(window, Native.HWND_BOTTOM, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
            try { work(); }
            finally { KeepOnTop(); }
        }

        // Ours must be the first "Shell_TrayWnd" in Z-order (that's the one apps find)
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool SetProp(IntPtr h, string name, IntPtr v);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetProp(IntPtr h, string name);

        // Apps' ITaskbarList calls (progress bars, badges, MarkFullscreenWindow: how browsers and players say they're
        // fullscreen) look up "TaskbandHWND" on the first Shell_TrayWnd, which is ours: point it at Explorer's (as ManagedShell)
        static void LendTaskband()
        {
            IntPtr ex = Explorer();
            if (window == IntPtr.Zero || ex == IntPtr.Zero) return;
            IntPtr band = GetProp(ex, "TaskbandHWND");
            if (band != IntPtr.Zero && GetProp(window, "TaskbandHWND") != band) SetProp(window, "TaskbandHWND", band);
        }

        public static void KeepOnTop()
        {
            LendTaskband();
            if (window != IntPtr.Zero) Native.SetWindowPos(window, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
        }

        static IntPtr explorer;

        // Explorer's real taskbar window (looked up again after Explorer restarts)
        public static IntPtr Explorer()
        {
            if (explorer != IntPtr.Zero && Native.IsWindow(explorer)) return explorer;
            IntPtr found = IntPtr.Zero;
            Native.EnumWindows((h, l) =>
            {
                int pid;
                if (Native.ClassOf(h) != "Shell_TrayWnd") return true;
                Native.GetWindowThreadProcessId(h, out pid);
                if (pid == Self) return true;
                found = h;
                return false;
            }, IntPtr.Zero);
            return explorer = found;
        }

        static IntPtr Proc(IntPtr h, int msg, IntPtr w, IntPtr l)
        {
            try
            {
                if (msg == 0x10) { DestroyWindow(h); return IntPtr.Zero; }   // WM_CLOSE
                if (msg == 0x2) { PostQuitMessage(0); return IntPtr.Zero; } // WM_DESTROY
                if (msg == 0x4A) // WM_COPYDATA
                {
                    var cds = (COPYDATASTRUCT)Marshal.PtrToStructure(l, typeof(COPYDATASTRUCT));
                    if (cds.dwData.ToInt64() == 1 && cds.cbData >= 24) Read(cds.lpData, cds.cbData); // 1 = Shell_NotifyIcon
                    IntPtr mine;
                    if (Answer(cds, out mine)) return mine;
                    IntPtr r;
                    IntPtr explorer = Explorer();
                    if (explorer != IntPtr.Zero && SendMessageTimeout(explorer, msg, w, l, 0x2, 3000, out r) != IntPtr.Zero) return r; // SMTO_ABORTIFHUNG
                    return new IntPtr(1);
                }
                // Sized to the bar now: if anything shows it, it would swallow the menu bar's clicks (Cairo #287)
                if (msg == 0x47 && (Native.GetWindowLong(h, Native.GWL_STYLE) & 0x10000000) != 0) // WM_WINDOWPOSCHANGED, WS_VISIBLE
                    Native.SetWindowLong(h, Native.GWL_STYLE, Native.GetWindowLong(h, Native.GWL_STYLE) & ~0x10000000);
                // WM_USER+372 is posted: sent, it put Explorer into a crash loop after a restart (RetroBar #942, ManagedShell #113)
                if (msg == 0x400 + 372) { IntPtr ex = Explorer(); if (ex != IntPtr.Zero) Native.PostMessage(ex, msg, w, l); return IntPtr.Zero; }
                // Anything else meant for the taskbar (commands, app bar notices) goes to Explorer as it is
                if (msg == 0x111 || (msg >= 0x400 && msg < 0xC000))
                {
                    IntPtr r, explorer = Explorer();
                    if (explorer != IntPtr.Zero && SendMessageTimeout(explorer, msg, w, l, 0x2, 3000, out r) != IntPtr.Zero) return r;
                    return IntPtr.Zero;
                }
            }
            catch (Exception e) { Log.Write(e); }
            return DefWindowProc(h, msg, w, l);
        }

        // Where apps are told the taskbar and their icons are: the menu bar at the top (physical px). Explorer's answer
        // described its hidden taskbar at the bottom, so menus that place themselves by it (Steam's) opened under the bar.
        // Ours is also sized to the bar (still never shown): apps that just read the "Shell_TrayWnd" rect learn it too.
        static RECT host;
        static readonly Dictionary<long, RECT> placed = new Dictionary<long, RECT>(); // icon -> its spot on the bar (locked)
        static long IconKey(uint hwnd, uint id) { return ((long)hwnd << 32) | id; }

        public static void SetHost(RECT bar)
        {
            host = bar;
            if (window != IntPtr.Zero) Native.SetWindowPos(window, Native.HWND_TOPMOST, bar.Left, bar.Top, bar.Width, bar.Height, Native.SWP_NOACTIVATE);
        }

        static readonly Dictionary<Guid, RECT> placedGuid = new Dictionary<Guid, RECT>(); // the same, for icons added by GUID (they ask by it alone)
        public static void Place(TrayIcon t, RECT r) { lock (placed) { placed[IconKey((uint)t.Hwnd.ToInt64(), t.Id)] = r; if (t.Guid != Guid.Empty) placedGuid[t.Guid] = r; } }

        // (on the tray thread) questions answered here, as ManagedShell does; false: it goes to Explorer as before
        static bool Answer(COPYDATASTRUCT cds, out IntPtr result)
        {
            result = IntPtr.Zero;
            long kind = cds.dwData.ToInt64();
            if (kind == 0 && host.Width > 0 && cds.cbData == Marshal.SizeOf(typeof(APPBARMSGDATAV3)))
            {
                var amd = (APPBARMSGDATAV3)Marshal.PtrToStructure(cds.lpData, typeof(APPBARMSGDATAV3));
                switch (amd.dwMessage)
                {
                    case 5: // ABM_GETTASKBARPOS: the menu bar at the top
                        // (admin Glass writes into the memory of the process the message names: never an elevated one, so a
                        // low-rights app can't aim that write at another admin process; those get Explorer's answer)
                        if (!NotElevated(amd.dwSourceProcessId)) return false;
                        IntPtr p = SHLockShared(new IntPtr(amd.hSharedMemory), (uint)amd.dwSourceProcessId);
                        if (p == IntPtr.Zero) return false;
                        try
                        {
                            var abd = (APPBARDATAV2)Marshal.PtrToStructure(p, typeof(APPBARDATAV2));
                            abd.rc = host;
                            abd.uEdge = 1; // ABE_TOP
                            Marshal.StructureToPtr(abd, p, false);
                        }
                        finally { SHUnlockShared(p); }
                        result = new IntPtr(1);
                        return true;
                    case 4: // ABM_GETSTATE: "always on top", not Explorer's auto-hide (browsers left a gap at the edge when maximized)
                        if (amd.abd.hWnd == (uint)Explorer().ToInt64()) return false; // asked about Explorer's own bar: its real state
                        result = new IntPtr(2);
                        return true;
                    case 7: case 11: // ABM_GETAUTOHIDEBAR(EX): there is none
                        return true;
                    case 6: case 9: // ABM_ACTIVATE / ABM_WINDOWPOSCHANGED: passed on, they raised Explorer's hidden taskbar
                        result = new IntPtr(1);
                        return true;
                }
                return false;
            }
            if (kind == 3 && cds.cbData >= Marshal.SizeOf(typeof(WINNOTIFYICONIDENTIFIER)))
            {
                var id = (WINNOTIFYICONIDENTIFIER)Marshal.PtrToStructure(cds.lpData, typeof(WINNOTIFYICONIDENTIFIER));
                RECT r;
                bool known;
                lock (placed) known = id.guidItem != Guid.Empty ? placedGuid.TryGetValue(id.guidItem, out r) : placed.TryGetValue(IconKey(id.hWnd, id.uID), out r);
                if (!known) return false;
                // 1: its top-left corner, 2: its size (as Explorer answers)
                if (id.dwMessage == 1) { result = new IntPtr((r.Top << 16) | (r.Left & 0xFFFF)); return true; }
                if (id.dwMessage == 2) { result = new IntPtr((r.Height << 16) | (r.Width & 0xFFFF)); return true; }
            }
            return false;
        }

        [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr process, int access, out IntPtr token);
        [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token, int cls, out int value, int length, out int returned);

        // true only when the process runs with normal rights (it can be opened and its token says "not elevated")
        internal static bool NotElevated(int pid)
        {
            IntPtr proc = Native.OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if (proc == IntPtr.Zero) return false;
            try
            {
                IntPtr token;
                if (!OpenProcessToken(proc, 0x8, out token)) return false; // TOKEN_QUERY
                try { int elevated, got; return GetTokenInformation(token, 20, out elevated, 4, out got) && elevated == 0; } // TokenElevation
                finally { Native.CloseHandle(token); }
            }
            finally { Native.CloseHandle(proc); }
        }

        // Self-check: the layouts match what Windows sends (64 / 40 bytes) and a placed icon's corner and size come back packed
        public static string AnswerCheck()
        {
            var t = new TrayIcon { Hwnd = new IntPtr(0x1234), Id = 7 };
            Place(t, new RECT { Left = 2500, Top = 0, Right = 2546, Bottom = 54 });
            var g = new TrayIcon { Hwnd = new IntPtr(0x5678), Id = 1, Guid = Guid.NewGuid() }; // (asked by its GUID alone, hWnd/uID 0)
            Place(g, new RECT { Left = 2600, Top = 0, Right = 2646, Bottom = 54 });
            var id = new WINNOTIFYICONIDENTIFIER { dwMagic = 0x34753423, dwMessage = 1, cbSize = Marshal.SizeOf(typeof(WINNOTIFYICONIDENTIFIER)), hWnd = 0x1234, uID = 7 };
            IntPtr mem = Marshal.AllocHGlobal(id.cbSize);
            try
            {
                Marshal.StructureToPtr(id, mem, false);
                var cds = new COPYDATASTRUCT { dwData = new IntPtr(3), cbData = id.cbSize, lpData = mem };
                IntPtr r1, r2;
                Answer(cds, out r1);
                id.dwMessage = 2; Marshal.StructureToPtr(id, mem, false);
                Answer(cds, out r2);
                var byGuid = new WINNOTIFYICONIDENTIFIER { dwMagic = 0x34753423, dwMessage = 1, cbSize = id.cbSize, guidItem = g.Guid };
                Marshal.StructureToPtr(byGuid, mem, false);
                IntPtr r3;
                Answer(cds, out r3);
                long corner = r1.ToInt64(), size = r2.ToInt64();
                bool ok = Marshal.SizeOf(typeof(APPBARMSGDATAV3)) == 64 && id.cbSize == 40 && corner == 2500 && size == ((54L << 16) | 46) && r3.ToInt64() == 2600;
                bool tips = DrawsOwnTip(new TrayIcon { Version = 4, ShowTip = false }) && !DrawsOwnTip(new TrayIcon { Version = 4 }) && !DrawsOwnTip(new TrayIcon { Version = 3, ShowTip = false });
                return (ok && tips ? "PASS" : "FAIL") + " tray answers: taskbar position and icon rect layouts, icon corner and size (also by GUID), own hover cards";
            }
            finally { Marshal.FreeHGlobal(mem); lock (placed) { placed.Remove(IconKey(0x1234, 7)); placed.Remove(IconKey(0x5678, 1)); placedGuid.Remove(g.Guid); } }
        }

        // NIM_ADD 0, NIM_MODIFY 1, NIM_DELETE 2, NIM_SETVERSION 4
        // --shot self-check: a fake "add icon" (message 0) or "remove" (2) for window h, read like a real one
        public const string TestTip = "glass-self-test";
        public static void Feed(int message, IntPtr h)
        {
            var d = new TRAYDATA { Signature = 0x34753423, Message = message, hWnd = (uint)h.ToInt64(), uID = 4242, uFlags = 0x4 | 0x1, uCallbackMessage = 0x8063, szTip = TestTip, szInfo = "", szInfoTitle = "" };
            int size = Marshal.SizeOf(typeof(TRAYDATA));
            IntPtr p = Marshal.AllocHGlobal(size);
            try { Marshal.StructureToPtr(d, p, false); Read(p, size); }
            finally { Marshal.FreeHGlobal(p); }
        }

        static void Read(IntPtr data, int count)
        {
            int size = Marshal.SizeOf(typeof(TRAYDATA));
            TRAYDATA d;
            if (count >= size) d = (TRAYDATA)Marshal.PtrToStructure(data, typeof(TRAYDATA));
            else
            {
                // Older apps send a shorter structure: copy what's there into a full-size buffer
                IntPtr buf = Marshal.AllocHGlobal(size);
                try
                {
                    var zero = new byte[size];
                    Marshal.Copy(zero, 0, buf, size);
                    var bytes = new byte[count];
                    Marshal.Copy(data, bytes, 0, count);
                    Marshal.Copy(bytes, 0, buf, count);
                    d = (TRAYDATA)Marshal.PtrToStructure(buf, typeof(TRAYDATA));
                }
                finally { Marshal.FreeHGlobal(buf); }
            }
            if (d.Signature != 0x34753423) return;
            var hwnd = new IntPtr(d.hWnd);
            int pid;
            Native.GetWindowThreadProcessId(hwnd, out pid);
            Guid guid = (d.uFlags & 0x20) != 0 ? d.guidItem : Guid.Empty; // NIF_GUID
            BitmapSource img = null;
            if ((d.uFlags & 0x2) != 0 && d.hIcon != 0) img = Picture(new IntPtr(d.hIcon)); // NIF_ICON
            int message = d.Message;
            uint flags = d.uFlags, id = d.uID, cb = d.uCallbackMessage, version = d.uVersion;
            string tip = (flags & 0x4) != 0 ? d.szTip : null; // NIF_TIP
            bool? hidden = (flags & 0x8) != 0 && (d.dwStateMask & 1) != 0 ? (d.dwState & 1) != 0 : (bool?)null; // NIF_STATE, NIS_HIDDEN
            if (App.Wpf == null) return;
            App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
            {
                try { Apply(message, hwnd, id, guid, flags, cb, version, img, tip, hidden, pid); }
                catch (Exception e) { Log.Write(e); }
            }));
        }

        static BitmapSource Picture(IntPtr hIcon)
        {
            IntPtr copy = CopyIcon(hIcon); // the app may destroy its icon right after
            if (copy == IntPtr.Zero) return null;
            try
            {
                BitmapSource b = Trim(Imaging.CreateBitmapSourceFromHIcon(copy, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions()));
                b.Freeze();
                return b;
            }
            catch { return null; }
            finally { DestroyIcon(copy); }
        }

        // Some apps draw their icon small inside a big see-through square, so it looked tiny next to the others:
        // the empty border is cut off (to a square around what's drawn) so every icon fills its slot the same
        public static BitmapSource Trim(BitmapSource b)
        {
            if (b.Format != System.Windows.Media.PixelFormats.Bgra32 && b.Format != System.Windows.Media.PixelFormats.Pbgra32)
                b = new FormatConvertedBitmap(b, System.Windows.Media.PixelFormats.Bgra32, null, 0);
            int w = b.PixelWidth, h = b.PixelHeight;
            var px = new byte[w * h * 4];
            b.CopyPixels(px, w * 4, 0);
            int left = w, top = h, right = -1, bottom = -1;
            for (int y = 0; y < h; y++)
                for (int x = 0; x < w; x++)
                    if (px[(y * w + x) * 4 + 3] > 24) { left = Math.Min(left, x); right = Math.Max(right, x); top = Math.Min(top, y); bottom = Math.Max(bottom, y); }
            if (right < 0) return b; // all see-through
            int size = Math.Max(right - left + 1, bottom - top + 1);
            if (size >= Math.Max(w, h) * 0.8) return b; // already fills it
            size = Math.Min(Math.Min(w, h), size + 2); // (a pixel of air around it)
            int cx = (left + right + 1) / 2, cy = (top + bottom + 1) / 2;
            int x0 = Math.Max(0, Math.Min(w - size, cx - size / 2)), y0 = Math.Max(0, Math.Min(h - size, cy - size / 2));
            return new CroppedBitmap(b, new Int32Rect(x0, y0, size, size));
        }

        // One-colour icons drawn for Windows' taskbar theme (black when Windows says "light", white when "dark") are
        // turned to the bar's own look, as macOS does with menu bar icons: black ones were invisible on the dark bar.
        // Coloured icons are left alone.
        public static BitmapSource ForBar(TrayIcon icon, bool light)
        {
            if (icon.Image == null) return null;
            if (icon.ShownFrom != icon.Image || icon.ShownLight != light) { icon.Shown = Ink(icon.Image, light); icon.ShownFrom = icon.Image; icon.ShownLight = light; }
            return icon.Shown;
        }

        public static BitmapSource Ink(BitmapSource b, bool light)
        {
            try
            {
                var c = new FormatConvertedBitmap(b, System.Windows.Media.PixelFormats.Bgra32, null, 0);
                int w = c.PixelWidth, h = c.PixelHeight;
                var px = new byte[w * h * 4];
                c.CopyPixels(px, w * 4, 0);
                int seen = 0, grey = 0; long sum = 0;
                for (int i = 0; i < px.Length; i += 4)
                {
                    if (px[i + 3] <= 24) continue;
                    int bl = px[i], g = px[i + 1], r = px[i + 2];
                    seen++; sum += (r * 54 + g * 183 + bl * 19) >> 8;
                    if (Math.Max(r, Math.Max(g, bl)) - Math.Min(r, Math.Min(g, bl)) < 40) grey++;
                }
                if (seen == 0 || grey < seen * 0.9) return b; // (coloured: as the app drew it)
                double lum = (double)sum / seen;
                if (light ? lum < 170 : lum > 90) return b; // (already shows on this bar)
                for (int i = 0; i < px.Length; i += 4) { px[i] = (byte)(255 - px[i]); px[i + 1] = (byte)(255 - px[i + 1]); px[i + 2] = (byte)(255 - px[i + 2]); }
                BitmapSource o = BitmapSource.Create(w, h, b.DpiX, b.DpiY, System.Windows.Media.PixelFormats.Bgra32, null, px, w * 4);
                o.Freeze();
                return o;
            }
            catch (Exception e) { Log.Write(e); return b; }
        }

        public static string InkCheck()
        {
            Func<byte, byte, byte, BitmapSource> dot = (r, g, bl) =>
            {
                var px = new byte[8 * 8 * 4];
                for (int i = 0; i < px.Length; i += 4) { px[i] = bl; px[i + 1] = g; px[i + 2] = r; px[i + 3] = 255; }
                var s = BitmapSource.Create(8, 8, 96, 96, System.Windows.Media.PixelFormats.Bgra32, null, px, 32); s.Freeze(); return s;
            };
            Func<BitmapSource, int> red = s => { var p = new byte[4]; s.CopyPixels(new Int32Rect(0, 0, 1, 1), p, 4, 0); return p[2]; };
            BitmapSource black = dot(10, 10, 10), white = dot(245, 245, 245), blue = dot(20, 90, 230);
            bool ok = red(Ink(black, false)) > 200 && Ink(black, true) == black && red(Ink(white, true)) < 60 && Ink(white, false) == white && Ink(blue, false) == blue;
            return (ok ? "PASS" : "FAIL") + " tray icon ink: black icons turn white on the dark bar, white ones dark on the light bar, coloured ones stay";
        }

        public static string TrimCheck()
        {
            var px = new byte[32 * 32 * 4];
            for (int y = 12; y < 20; y++) for (int x = 12; x < 20; x++) px[(y * 32 + x) * 4 + 3] = 255; // an 8 px dot in a 32 px square
            BitmapSource small = Trim(BitmapSource.Create(32, 32, 96, 96, System.Windows.Media.PixelFormats.Bgra32, null, px, 128));
            var full = new byte[16 * 16 * 4];
            for (int i = 3; i < full.Length; i += 4) full[i] = 255;
            BitmapSource whole = Trim(BitmapSource.Create(16, 16, 96, 96, System.Windows.Media.PixelFormats.Bgra32, null, full, 64));
            bool ok = small.PixelWidth == 10 && small.PixelHeight == 10 && whole.PixelWidth == 16;
            return (ok ? "PASS" : "FAIL") + " tray icon trim: a small drawing in a big square fills its slot";
        }

        static void Apply(int message, IntPtr hwnd, uint id, Guid guid, uint flags, uint cb, uint version, BitmapSource img, string tip, bool? hidden, int pid)
        {
            TrayIcon t = Icons.FirstOrDefault(i => guid != Guid.Empty ? i.Guid == guid : i.Hwnd == hwnd && i.Id == id);
            if (message == 2) { if (t != null) Icons.Remove(t); }
            else
            {
                if (t == null)
                {
                    if (message != 0 && message != 1) return;
                    t = new TrayIcon { Hwnd = hwnd, Id = id, Guid = guid, Pid = pid, Exe = Native.ProcessPath(pid) ?? "" };
                    Icons.Add(t);
                }
                t.Hwnd = hwnd; t.Id = id; t.Pid = pid;
                if (message == 4) t.Version = version;
                if ((flags & 0x1) != 0) t.Callback = cb; // NIF_MESSAGE
                if (img != null) t.Image = img;
                if (tip != null) t.Tip = tip;
                if ((flags & 0x80) != 0) t.ShowTip = true; else if (message == 0) t.ShowTip = false; // (a modify may leave the flag out)
                if (hidden.HasValue) t.Hidden = hidden.Value;
            }
            // Icons whose app has gone (crashed without removing them)
            Icons.RemoveAll(i => !Native.IsWindow(i.Hwnd));
            if (Changed != null) Changed();
        }

        // What the menu bar shows: one icon per app. Windows' own icons are left out (the bar and Control Center
        // already have volume, network and security), except "Safely Remove Hardware" for USB drives.
        // Self-check: one icon per app, its newest live one, in the place the app first took; a dead one never shown
        internal static string ShownCheck()
        {
            var a = new System.Windows.Interop.HwndSource(new System.Windows.Interop.HwndSourceParameters("shown check a") { Width = 1, Height = 1, WindowStyle = 0 });
            var b = new System.Windows.Interop.HwndSource(new System.Windows.Interop.HwndSourceParameters("shown check b") { Width = 1, Height = 1, WindowStyle = 0 });
            var img = BitmapSource.Create(1, 1, 96, 96, System.Windows.Media.PixelFormats.Bgra32, null, new byte[4], 4);
            Func<IntPtr, string, string, TrayIcon> make = (h, exe, tip) => new TrayIcon { Hwnd = h, Id = 77, Pid = 4, Exe = exe, Tip = tip, Image = img };
            var made = new[] {
                make(a.Handle, "C:\\check\\one.exe", "one old"), make(b.Handle, "C:\\check\\two.exe", "two"),
                make(a.Handle, "C:\\check\\one.exe", "one new"), make(new IntPtr(0x7FFFFFF0), "C:\\check\\one.exe", "one dead") };
            made[2].Id = 78; made[3].Id = 79;
            try
            {
                Icons.AddRange(made);
                var mine = Shown.Where(i => (i.Exe ?? "").StartsWith("C:\\check\\")).Select(i => i.Tip).ToList();
                string got = string.Join(", ", mine);
                return (got == "one new, two" ? "PASS" : "FAIL") + " menu bar tray icons: newest live icon per app, in its first place (" + got + ")";
            }
            finally { foreach (var i in made) Icons.Remove(i); a.Dispose(); b.Dispose(); }
        }

        static readonly Dictionary<string, int> firstSeen = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase); // (the order apps' icons first came)
        public static List<TrayIcon> Shown
        {
            get
            {
                // one per app: its newest live icon (a killed instance's leftover showed a stale mode; an icon whose window is
                // gone is never shown), in the place the app first took (a restarted app keeps its spot instead of moving last)
                var newest = new Dictionary<string, TrayIcon>(StringComparer.OrdinalIgnoreCase);
                var order = new List<string>();
                foreach (TrayIcon i in Icons)
                {
                    if (i.Hidden || i.Image == null || i.Pid == Self || !Native.IsWindow(i.Hwnd)) continue;
                    string file = System.IO.Path.GetFileName(i.Exe ?? "").ToLowerInvariant();
                    bool windows = file == "explorer.exe" || file == "securityhealthsystray.exe" || file == "";
                    if (windows && !i.Tip.StartsWith("Safely Remove", StringComparison.OrdinalIgnoreCase)) continue;
                    string key = windows ? "\\" + i.Key : i.Exe; // (each "Safely Remove" its own)
                    if (!newest.ContainsKey(key)) order.Add(key);
                    newest[key] = i;
                    if (!firstSeen.ContainsKey(key)) firstSeen[key] = firstSeen.Count;
                }
                return order.OrderBy(k => firstSeen[k]).Select(k => newest[k]).ToList();
            }
        }

        // The same messages Explorer sends when an icon is clicked; at = the click point on screen (physical px)
        // false = not sent. Glass runs as admin, so it only sends an app's own tray message (WM_USER and up, which
        // every real tray icon uses), never system messages like close or menu commands that an icon could ask for
        // to reach an admin window Windows would otherwise protect.
        // twice = the second press of a double-click (Windows sends WM_LBUTTONDBLCLK then; many apps open on it)
        public static bool Click(TrayIcon t, bool right, POINT at, bool twice = false)
        {
            if (t.Callback < 0x400 || !Native.IsWindow(t.Hwnd)) return false;
            if (hoverWait != null) hoverWait.Stop(); // (its hover tip doesn't pop up over the menu it opens)
            Native.AllowSetForegroundWindow(t.Pid); // lets the app bring up its window or menu
            int down = right ? 0x204 : twice ? 0x203 : 0x201, up = right ? 0x205 : 0x202;
            Send(t, at, down);
            Send(t, at, up);
            // NIN_SELECT / WM_CONTEXTMENU follow for version 3 too (Explorer does; apps waiting for them needed a double
            // click or ignored right click), but not after a double-click: an app opening on NIN_SELECT shut again
            if (t.Version >= 3 && !twice) Send(t, at, right ? 0x7B : 0x400);
            return true;
        }

        // Hovering an icon, as Explorer does: an app drawing its own hover card (version 4 without the standard tooltip) is
        // told to open / close it (NIN_POPUPOPEN / NIN_POPUPCLOSE); the rest get a mouse move (some refresh their tooltip then)
        public static void Hover(TrayIcon t, POINT at, bool enter)
        {
            if (t.Callback < 0x400 || !Native.IsWindow(t.Hwnd)) return;
            if (!DrawsOwnTip(t)) { if (enter) Send(t, at, 0x200); return; }
            // As Explorer: the app's own tip opens once the mouse rests on it (the hover time), and closes only if it opened
            if (enter)
            {
                hovered = t; hoverAt = at;
                if (hoverWait == null)
                {
                    hoverWait = new System.Windows.Threading.DispatcherTimer();
                    hoverWait.Tick += (s, e) => { hoverWait.Stop(); if (hovered != null && Native.IsWindow(hovered.Hwnd)) { tipOpen = hovered; Send(tipOpen, hoverAt, 0x406); } };
                }
                hoverWait.Interval = SystemParameters.MouseHoverTime;
                hoverWait.Stop(); hoverWait.Start();
                return;
            }
            if (hovered == t) { hovered = null; hoverWait.Stop(); }
            if (tipOpen == t) { tipOpen = null; Send(t, at, 0x407); }
        }

        static System.Windows.Threading.DispatcherTimer hoverWait;
        static TrayIcon hovered, tipOpen; // the icon under the mouse; the one whose tip was opened (NIN_POPUPOPEN)
        static POINT hoverAt;

        public static bool DrawsOwnTip(TrayIcon t) { return t.Version >= 4 && !t.ShowTip; }

        // Version 4: the point in wParam, message and icon id in lParam; older: the id in wParam, the message in lParam.
        // SendNotifyMessage like Explorer: handled ahead of the app's queued input, without waiting on it.
        static void Send(TrayIcon t, POINT at, int msg)
        {
            if (t.Version >= 4) SendNotifyMessage(t.Hwnd, (int)t.Callback, new IntPtr((at.Y << 16) | (at.X & 0xFFFF)), new IntPtr(((int)t.Id << 16) | (msg & 0xFFFF)));
            else SendNotifyMessage(t.Hwnd, (int)t.Callback, new IntPtr(t.Id), new IntPtr(msg));
        }
    }

    // Explorer's taskbar stays hidden while Glass runs (the dock and menu bar replace it); it's shown again when
    // Glass quits. Explorer sometimes shows it again by itself, so it's hidden again whenever that happens.
    public static class Taskbar
    {
        static bool on;
        static System.Windows.Threading.DispatcherTimer timer;
        static IntPtr lastFront; // the last window in front that isn't the taskbar

        public static void Hide()
        {
            on = true;
            AutoHide(true);
            Apply();
            if (timer != null) { timer.Start(); return; } // switched back on: the watcher below is already there
            Events.Raised += (ev, h) =>
            {
                if (!on) return;
                if (ev == Native.EVENT_SYSTEM_FOREGROUND)
                {
                    IntPtr f = Native.GetForegroundWindow();
                    if (f != IntPtr.Zero && !IsTaskbar(f)) lastFront = f;
                    else if (f != IntPtr.Zero && !Native.IsWindowVisible(f)) GiveFront("the hidden taskbar took the front");
                }
                else if (ev == Native.EVENT_OBJECT_SHOW && IsTaskbar(h)) HideBar(h);
            };
            timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            timer.Tick += (s, e) => Apply();
            timer.Start();
        }

        public static void Restore()
        {
            if (!on) return;
            on = false;
            if (timer != null) timer.Stop();
            AutoHide(false);
            foreach (IntPtr h in Bars()) Native.ShowWindow(h, 8); // SW_SHOWNA
        }

        static void Apply()
        {
            if (!on) return;
            foreach (IntPtr h in Bars()) if (Native.IsWindowVisible(h)) HideBar(h);
        }

        // Explorer shows the taskbar again, and can give it the front, when an app flashes for attention (a Discord or
        // WhatsApp message). Hidden while it had the front, nothing was left in front: a game stood frozen with the cursor
        // showing until clicked. The front goes straight back to where it was (allowed: nobody has it then).
        // Like Seelen UI: the front moves off the taskbar first (Explorer keeps a focused taskbar up), then it's hidden.
        // Like ManagedShell: sunk to the bottom and hidden without activating anything (SW_HIDE activates another window).
        static void HideBar(IntPtr h)
        {
            if (Native.GetForegroundWindow() == h) GiveFront("the taskbar had the front");
            // 0x80: SWP_HIDEWINDOW; 0x4000: SWP_ASYNCWINDOWPOS, Glass never waits on a busy Explorer (Seelen UI hides with ShowWindowAsync)
            Native.SetWindowPos(h, Native.HWND_BOTTOM, 0, 0, 0, 0, 0x4000 | 0x80 | Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
            if (Native.GetForegroundWindow() == IntPtr.Zero) GiveFront("nothing was in front after hiding the taskbar");
        }

        // Back to the window that had the front (the game). Always allowed once nobody has it (after the hide); while the
        // taskbar has it Windows may refuse, and then the hide that follows leaves nobody and the second try works.
        // (No AttachThreadInput to Explorer's thread: Seelen UI #2046, it hung forever on this Windows build.) Logged.
        static void GiveFront(string why)
        {
            if (lastFront == IntPtr.Zero || !Native.IsWindowVisible(lastFront) || Native.IsIconic(lastFront)) return;
            bool ok = Native.SetForegroundWindow(lastFront);
            Log.Write(why + ": gave it back" + (ok ? "" : " (Windows refused)"));
        }

        // Explorer's taskbar on auto-hide while Glass runs (as Seelen UI and ManagedShell do): Explorer has less reason to
        // bring it up and give it the front when an app flashes. Set only if it was off (setting it again makes Explorer
        // show the bar); remembered in Glass's settings, so after a crash the next quit still puts it back.
        static void AutoHide(bool hide)
        {
            try
            {
                IntPtr bar = TrayService.Explorer();
                if (bar == IntPtr.Zero) return;
                var d = new APPBARDATA { cbSize = Marshal.SizeOf(typeof(APPBARDATA)), hWnd = bar };
                if (hide)
                {
                    int state = 0;
                    TrayService.Aside(() => state = Native.SHAppBarMessage(4, ref d)); // ABM_GETSTATE
                    if ((state & 1) != 0) return; // already auto-hide (yours, or ours from before a crash)
                    Settings.Set("taskbar_autohide_ours", "1");
                    d.lParam = new IntPtr(1); // ABS_AUTOHIDE
                }
                else
                {
                    if (Settings.Get("taskbar_autohide_ours", "") != "1") return; // it was yours: left as it is
                    Settings.Set("taskbar_autohide_ours", "");
                    d.lParam = new IntPtr(2); // ABS_ALWAYSONTOP: as it was
                }
                TrayService.Aside(() => Native.SHAppBarMessage(10, ref d)); // ABM_SETSTATE
            }
            catch (Exception e) { Log.Write(e); }
        }

        static bool IsTaskbar(IntPtr h)
        {
            string c = Native.ClassOf(h);
            if (c != "Shell_TrayWnd" && c != "Shell_SecondaryTrayWnd") return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            return pid != Native.Pid;
        }

        static List<IntPtr> Bars()
        {
            var list = new List<IntPtr>();
            Native.EnumWindows((h, l) => { if (IsTaskbar(h)) list.Add(h); return true; }, IntPtr.Zero);
            return list;
        }
    }
}
