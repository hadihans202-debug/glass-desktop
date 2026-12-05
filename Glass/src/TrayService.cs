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
        public int Pid;
        public string Exe; // full path of the app that owns it
        public string Key { get { return Guid != Guid.Empty ? Guid.ToString() : Hwnd.ToInt64() + ":" + Id; } }
    }

    public static class TrayService
    {
        public static readonly List<TrayIcon> Icons = new List<TrayIcon>(); // UI thread only
        public static event Action Changed;
        static IntPtr window;
        static WndProc proc; // kept alive: Windows calls it
        static Thread thread;
        static readonly int Self = System.Diagnostics.Process.GetCurrentProcess().Id;

        delegate IntPtr WndProc(IntPtr h, int msg, IntPtr w, IntPtr l);

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct WNDCLASSEX { public int cbSize, style; public WndProc lpfnWndProc; public int cbClsExtra, cbWndExtra; public IntPtr hInstance, hIcon, hCursor, hbrBackground; public string lpszMenuName, lpszClassName; public IntPtr hIconSm; }
        [StructLayout(LayoutKind.Sequential)] struct COPYDATASTRUCT { public IntPtr dwData; public int cbData; public IntPtr lpData; }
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

        public static bool Running { get { return window != IntPtr.Zero; } }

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
        public static void KeepOnTop()
        {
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
                    IntPtr r;
                    IntPtr explorer = Explorer();
                    if (explorer != IntPtr.Zero && SendMessageTimeout(explorer, msg, w, l, 0x2, 3000, out r) != IntPtr.Zero) return r; // SMTO_ABORTIFHUNG
                    return new IntPtr(1);
                }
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
                if (hidden.HasValue) t.Hidden = hidden.Value;
            }
            // Icons whose app has gone (crashed without removing them)
            Icons.RemoveAll(i => !Native.IsWindow(i.Hwnd));
            if (Changed != null) Changed();
        }

        // What the menu bar shows: one icon per app. Windows' own icons are left out (the bar and Control Center
        // already have volume, network and security), except "Safely Remove Hardware" for USB drives.
        public static List<TrayIcon> Shown
        {
            get
            {
                var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                var list = new List<TrayIcon>();
                foreach (TrayIcon i in Icons)
                {
                    if (i.Hidden || i.Image == null || i.Pid == Self) continue;
                    string file = System.IO.Path.GetFileName(i.Exe ?? "").ToLowerInvariant();
                    bool windows = file == "explorer.exe" || file == "securityhealthsystray.exe" || file == "";
                    if (windows) { if (i.Tip.StartsWith("Safely Remove", StringComparison.OrdinalIgnoreCase)) list.Add(i); continue; }
                    if (seen.Add(i.Exe)) list.Add(i);
                }
                return list;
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
            Native.AllowSetForegroundWindow(t.Pid); // lets the app bring up its window or menu
            int down = right ? 0x204 : twice ? 0x203 : 0x201, up = right ? 0x205 : 0x202;
            if (t.Version >= 4)
            {
                IntPtr wp = new IntPtr((at.Y << 16) | (at.X & 0xFFFF));
                Post(t, wp, down, t.Id);
                Post(t, wp, up, t.Id);
                Post(t, wp, right ? 0x7B : 0x400, t.Id); // WM_CONTEXTMENU / NIN_SELECT
            }
            else
            {
                Native.PostMessage(t.Hwnd, (int)t.Callback, new IntPtr(t.Id), new IntPtr(down));
                Native.PostMessage(t.Hwnd, (int)t.Callback, new IntPtr(t.Id), new IntPtr(up));
            }
            return true;
        }

        static void Post(TrayIcon t, IntPtr wp, int msg, uint id)
        {
            Native.PostMessage(t.Hwnd, (int)t.Callback, wp, new IntPtr(((int)id << 16) | (msg & 0xFFFF)));
        }
    }

    // Explorer's taskbar stays hidden while Glass runs (the dock and menu bar replace it); it's shown again when
    // Glass quits. Explorer sometimes shows it again by itself, so it's hidden again whenever that happens.
    public static class Taskbar
    {
        static bool on;
        static System.Windows.Threading.DispatcherTimer timer;

        public static void Hide()
        {
            on = true;
            Apply();
            if (timer != null) { timer.Start(); return; } // switched back on: the watcher below is already there
            Events.Raised += (ev, h) => { if (on && ev == Native.EVENT_OBJECT_SHOW && IsTaskbar(h)) Native.ShowWindow(h, 0); };
            timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            timer.Tick += (s, e) => Apply();
            timer.Start();
        }

        public static void Restore()
        {
            if (!on) return;
            on = false;
            if (timer != null) timer.Stop();
            foreach (IntPtr h in Bars()) Native.ShowWindow(h, 8); // SW_SHOWNA
        }

        static void Apply()
        {
            if (!on) return;
            foreach (IntPtr h in Bars()) if (Native.IsWindowVisible(h)) Native.ShowWindow(h, 0); // SW_HIDE
        }

        static bool IsTaskbar(IntPtr h)
        {
            string c = Native.ClassOf(h);
            if (c != "Shell_TrayWnd" && c != "Shell_SecondaryTrayWnd") return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            return pid != System.Diagnostics.Process.GetCurrentProcess().Id;
        }

        static List<IntPtr> Bars()
        {
            var list = new List<IntPtr>();
            Native.EnumWindows((h, l) => { if (IsTaskbar(h)) list.Add(h); return true; }, IntPtr.Zero);
            return list;
        }
    }
}
