// Glass: Windows interop used by the dock, Spotlight, widgets and the minimize animation.
// Nothing here injects into other processes: only window messages, WinEvent notifications (out of context),
// DWM attributes on our own windows and DWM thumbnails.
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace Glass
{
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; public int Width { get { return Right - Left; } } public int Height { get { return Bottom - Top; } } }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct SIZE { public int cx, cy; }
    [StructLayout(LayoutKind.Sequential)] public struct MARGINS { public int L, R, T, B; }

    [StructLayout(LayoutKind.Sequential)]
    public struct WINDOWPLACEMENT { public int length, flags, showCmd; public POINT ptMin, ptMax; public RECT rcNormal; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MONITORINFO { public int cbSize; public RECT rcMonitor, rcWork; public int dwFlags; }

    [StructLayout(LayoutKind.Sequential)]
    public struct DWM_THUMBNAIL_PROPERTIES { public int dwFlags; public RECT rcDestination, rcSource; public byte opacity; public bool fVisible, fSourceClientAreaOnly; }

    [StructLayout(LayoutKind.Sequential)]
    public struct APPBARDATA { public int cbSize; public IntPtr hWnd; public int uCallbackMessage, uEdge; public RECT rc; public IntPtr lParam; }

    [StructLayout(LayoutKind.Sequential)]
    public struct SHQUERYRBINFO { public int cbSize; public long i64Size, i64NumItems; }

    [StructLayout(LayoutKind.Sequential)]
    public struct ANIMATIONINFO { public int cbSize, iMinAnimate; }


    [ComImport, Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IShellItemImageFactory { [PreserveSig] int GetImage(SIZE size, int flags, out IntPtr phbm); }

    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);
    public delegate void WinEventProc(IntPtr hook, int ev, IntPtr hwnd, int idObject, int idChild, int thread, int time);

    public static class Native
    {
        public static readonly int Pid = System.Diagnostics.Process.GetCurrentProcess().Id; // Glass's own
        public const int GWL_STYLE = -16, GWL_EXSTYLE = -20;
        public const int WS_VISIBLE = 0x10000000, WS_EX_TOOLWINDOW = 0x80, WS_EX_APPWINDOW = 0x40000, WS_EX_NOACTIVATE = 0x8000000,
            WS_EX_TRANSPARENT = 0x20, WS_EX_LAYERED = 0x80000, WS_EX_TOPMOST = 0x8;
        public const int SW_RESTORE = 9, SW_SHOWMINNOACTIVE = 7, SW_MINIMIZE = 6;
        public static readonly IntPtr HWND_BOTTOM = new IntPtr(1), HWND_TOP = IntPtr.Zero, HWND_TOPMOST = new IntPtr(-1), HWND_NOTOPMOST = new IntPtr(-2);
        public const int SWP_NOSIZE = 1, SWP_NOMOVE = 2, SWP_NOACTIVATE = 0x10, SWP_SHOWWINDOW = 0x40;
        public const int EVENT_SYSTEM_FOREGROUND = 3, EVENT_SYSTEM_MINIMIZESTART = 0x16, EVENT_SYSTEM_MINIMIZEEND = 0x17,
            EVENT_OBJECT_CREATE = 0x8000, EVENT_OBJECT_DESTROY = 0x8001, EVENT_OBJECT_SHOW = 0x8002, EVENT_OBJECT_HIDE = 0x8003,
            EVENT_OBJECT_NAMECHANGE = 0x800C, EVENT_OBJECT_CLOAKED = 0x8017, EVENT_OBJECT_UNCLOAKED = 0x8018, EVENT_OBJECT_LOCATIONCHANGE = 0x800B;
        public const int WINEVENT_OUTOFCONTEXT = 0, WINEVENT_SKIPOWNPROCESS = 2;

        [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc f, IntPtr l);
        [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc f, IntPtr l);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
        [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
        [DllImport("user32.dll")] public static extern int SetWindowLong(IntPtr h, int i, int v);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
        [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
        [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int pid);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] public static extern bool GetWindowPlacement(IntPtr h, ref WINDOWPLACEMENT p);
        [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
        [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, int flags);
        [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int msg, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr h, int flags);
        [DllImport("user32.dll")] public static extern IntPtr MonitorFromPoint(POINT p, int flags);
        [DllImport("user32.dll")] public static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFO mi);
        [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
        [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
        [DllImport("user32.dll")] public static extern bool ChangeWindowMessageFilterEx(IntPtr h, int msg, int action, IntPtr info);
        [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int pid);
        [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, int flags, UIntPtr extra);

        // An Alt tap first: Windows then lets Glass hand the front to h (or take it itself)
        public static void TakeForeground(IntPtr h)
        {
            keybd_event(0x12, 0, 0, UIntPtr.Zero);
            keybd_event(0x12, 0, 2, UIntPtr.Zero);
            SetForegroundWindow(h);
        }
        [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr h, int id, int mods, int vk);
        [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr h, int id);
        [DllImport("user32.dll")] public static extern IntPtr SetWinEventHook(int min, int max, IntPtr mod, WinEventProc proc, int pid, int tid, int flags);
        [DllImport("user32.dll")] public static extern bool UnhookWinEvent(IntPtr hook);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string name);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
        [DllImport("user32.dll")] public static extern bool SystemParametersInfo(int action, int param, ref ANIMATIONINFO info, int ini);

        [DllImport("dwmapi.dll")] public static extern int DwmSetWindowAttribute(IntPtr h, int attr, ref int value, int size);
        [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int value, int size);
        [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT value, int size);
        [DllImport("dwmapi.dll")] public static extern int DwmExtendFrameIntoClientArea(IntPtr h, ref MARGINS m);
        [DllImport("dwmapi.dll")] public static extern int DwmRegisterThumbnail(IntPtr dest, IntPtr src, out IntPtr thumb);
        [DllImport("dwmapi.dll")] public static extern int DwmUnregisterThumbnail(IntPtr thumb);
        [DllImport("dwmapi.dll")] public static extern int DwmUpdateThumbnailProperties(IntPtr thumb, ref DWM_THUMBNAIL_PROPERTIES p);
        [DllImport("dwmapi.dll")] public static extern int DwmQueryThumbnailSourceSize(IntPtr thumb, out SIZE size);
        [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, int msg, IntPtr w, IntPtr l, int flags, int timeout, out IntPtr result);
        [DllImport("user32.dll")] public static extern IntPtr GetClassLongPtr(IntPtr h, int index);
        [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")] public static extern IntPtr SendMessageTimeoutString(IntPtr h, int msg, IntPtr w, string l, int flags, int timeout, out IntPtr result);
        [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
        [DllImport("user32.dll")] public static extern bool LockWorkStation();
        [DllImport("user32.dll")] public static extern int SetWindowRgn(IntPtr h, IntPtr region, bool redraw);
        [DllImport("gdi32.dll")] public static extern IntPtr CreateRectRgn(int left, int top, int right, int bottom);
        [DllImport("user32.dll")] public static extern bool RegisterShellHookWindow(IntPtr h);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int RegisterWindowMessage(string name);
        [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public int cbSize; public uint dwTime; }
        [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);

        [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
        [DllImport("user32.dll")] static extern int QueryDisplayConfig(uint flags, ref uint paths, IntPtr pathArray, ref uint modes, IntPtr modeArray, out uint topology);

        // Windows is showing this screen on a projector or second display as a copy (Win+P Duplicate or Second screen only)
        public static bool Projecting()
        {
            uint paths, modes, topology;
            if (GetDisplayConfigBufferSizes(4, out paths, out modes) != 0) return false; // QDC_DATABASE_CURRENT
            IntPtr p = Marshal.AllocHGlobal((int)paths * 72), m = Marshal.AllocHGlobal((int)modes * 64); // DISPLAYCONFIG_PATH_INFO / MODE_INFO sizes
            try { return QueryDisplayConfig(4, ref paths, p, ref modes, m, out topology) == 0 && (topology == 2 || topology == 8); } // CLONE, EXTERNAL
            finally { Marshal.FreeHGlobal(p); Marshal.FreeHGlobal(m); }
        }

        // A path as one command-line argument: quoted, with a trailing backslash doubled ("D:\\" would otherwise
        // escape the closing quote and swallow the next argument)
        public static string Quote(string path) { return "\"" + (path.EndsWith("\\") ? path + "\\" : path) + "\""; }

        // Seconds since the last keyboard or mouse input anywhere
        public static double IdleSeconds()
        {
            var i = new LASTINPUTINFO { cbSize = Marshal.SizeOf(typeof(LASTINPUTINFO)) };
            return GetLastInputInfo(ref i) ? (Environment.TickCount - (int)i.dwTime) / 1000.0 : 0;
        }
        [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO { public int cbSize, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public RECT caretRect; }
        [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(int thread, ref GUITHREADINFO info);
        [DllImport("shell32.dll")] public static extern void DragAcceptFiles(IntPtr h, bool accept);
        // WPF registers its own drop handler on every window; Explorer (not admin) uses that first and Windows blocks it
        // into admin Glass (the "no" cursor), so it's taken off where the older file drop (WM_DROPFILES) is wanted
        [DllImport("ole32.dll")] public static extern int RevokeDragDrop(IntPtr h);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern int DragQueryFile(IntPtr drop, int i, StringBuilder file, int size);
        [DllImport("shell32.dll")] public static extern bool DragQueryPoint(IntPtr drop, out POINT p);
        [DllImport("shell32.dll")] public static extern void DragFinish(IntPtr drop);

        // A window is being moved or resized with the mouse right now (so a held button isn't a file drag)
        public static bool MovingWindow()
        {
            var g = new GUITHREADINFO { cbSize = Marshal.SizeOf(typeof(GUITHREADINFO)) };
            return GetGUIThreadInfo(0, ref g) && (g.flags & 0x2) != 0; // GUI_INMOVESIZE
        }

        // ---------------------------------------------------------- start a program as the signed-in user (Glass is admin)

        [ComImport, Guid("85CB6900-4D95-11CF-960C-0080C7F4EE85"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
        interface IShellWindows
        {
            int Count { get; }
            void Item(); void NewEnum(); void Register(); void RegisterPending(); void Revoke(); void OnNavigate(); void OnActivated(); // unused slots
            [return: MarshalAs(UnmanagedType.IDispatch)]
            object FindWindowSW([MarshalAs(UnmanagedType.Struct)] ref object loc, [MarshalAs(UnmanagedType.Struct)] ref object root, int cls, out int hwnd, int options);
        }
        [ComImport, Guid("6D5140C1-7436-11CE-8034-00AA006009FA"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IServiceProvider { [return: MarshalAs(UnmanagedType.IUnknown)] object QueryService(ref Guid service, ref Guid iid); }
        [ComImport, Guid("000214E2-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellBrowser
        {
            void S1(); void S2(); void S3(); void S4(); void S5(); void S6(); void S7(); void S8(); void S9(); void S10(); void S11(); void S12(); // unused slots
            IShellView QueryActiveShellView();
        }
        [ComImport, Guid("000214E3-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellView
        {
            void S1(); void S2(); void S3(); void S4(); void S5(); void S6(); void S7(); void S8(); void S9(); void S10(); void S11(); void S12(); // unused slots
            [return: MarshalAs(UnmanagedType.IUnknown)] object GetItemObject(int item, ref Guid iid);
        }

        // Runs file with args as the signed-in user, not as admin: Explorer's desktop runs it for us (the documented way
        // for an elevated app to start a normal one; "explorer.exe <file>" can't pass arguments)
        // Starts a program as the signed-in user, not as admin (Glass is admin): through Explorer's desktop window, or when
        // Windows doesn't hand that over (on this PC it never did: "Object reference not set", and banner buttons, jump
        // list tasks and Quick Look did nothing) as a child of Explorer. false: neither worked.
        // shortcut: after two failures the desktop window path stays off until Glass restarts (the fallback works; a retry cost a
        // COM round trip and a log line on every F6). Two: a first one at login, before Explorer is ready, can be passing
        static int deskShellFails;
        static bool deskShellBroken { get { return deskShellFails >= 2; } }
        public static bool RunAsUser(string file, string args)
        {
            if (!deskShellBroken)
            {
                string step = "shell windows";
                try
                {
                    var windows = (IShellWindows)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("9BA05972-F6A8-11CF-A442-00A0C90A8F39")));
                    object loc = 0, root = null; // CSIDL_DESKTOP
                    int hwnd;
                    step = "desktop window";
                    var sp = (IServiceProvider)windows.FindWindowSW(ref loc, ref root, 8, out hwnd, 1); // SWC_DESKTOP, SWFO_NEEDDISPATCH
                    Guid top = new Guid("4C96BE40-915C-11CF-99D3-00AA004AE837"), browserId = typeof(IShellBrowser).GUID, dispatch = new Guid("00020400-0000-0000-C000-000000000046");
                    step = "browser";
                    var browser = (IShellBrowser)sp.QueryService(ref top, ref browserId);
                    step = "view";
                    dynamic view = browser.QueryActiveShellView().GetItemObject(0, ref dispatch); // SVGIO_BACKGROUND
                    step = "execute";
                    dynamic shell = view.Application;
                    shell.ShellExecute(file, args, System.IO.Path.GetDirectoryName(file) ?? "", "open", 1);
                    return true;
                }
                catch (Exception e) { deskShellFails++; Log.Write("run as user: Explorer's desktop window gave no way in (" + step + ": " + e.Message + (deskShellBroken ? "); starting as a child of Explorer from now on" : "); as a child of Explorer this time, tried again next time")); }
            }
            return RunUnderExplorer(file, args);
        }

        // Started with Explorer as its parent process, so it gets Explorer's (normal user) rights: Windows' documented way
        // to start something not as admin, and needs no special privilege
        static bool RunUnderExplorer(string file, string args)
        {
            int pid;
            GetWindowThreadProcessId(GetShellWindow(), out pid);
            if (pid == 0) { Log.Write("run as user: no Explorer shell window"); return false; }
            IntPtr parent = OpenProcess(0x0080, false, pid), list = IntPtr.Zero, value = IntPtr.Zero; // PROCESS_CREATE_PROCESS
            if (parent == IntPtr.Zero) { Log.Write("run as user: can't open Explorer " + Marshal.GetLastWin32Error()); return false; }
            try
            {
                IntPtr size = IntPtr.Zero;
                InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref size);
                list = Marshal.AllocHGlobal(size);
                value = Marshal.AllocHGlobal(IntPtr.Size);
                Marshal.WriteIntPtr(value, parent);
                if (!InitializeProcThreadAttributeList(list, 1, 0, ref size) ||
                    !UpdateProcThreadAttribute(list, 0, (IntPtr)0x00020000, value, (IntPtr)IntPtr.Size, IntPtr.Zero, IntPtr.Zero)) // PROC_THREAD_ATTRIBUTE_PARENT_PROCESS
                { Log.Write("run as user: attribute " + Marshal.GetLastWin32Error()); return false; }
                var si = new STARTUPINFOEX();
                si.StartupInfo.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
                si.lpAttributeList = list;
                PROCESS_INFORMATION pi;
                var cmd = new StringBuilder(Quote(file) + (string.IsNullOrEmpty(args) ? "" : " " + args));
                if (!CreateProcess(null, cmd, IntPtr.Zero, IntPtr.Zero, false, 0x00080000, IntPtr.Zero, System.IO.Path.GetDirectoryName(file), ref si, out pi)) // EXTENDED_STARTUPINFO_PRESENT
                { Log.Write("run as user: CreateProcess " + Marshal.GetLastWin32Error()); return false; }
                CloseHandle(pi.hProcess); CloseHandle(pi.hThread);
                return true;
            }
            finally
            {
                if (list != IntPtr.Zero) { DeleteProcThreadAttributeList(list); Marshal.FreeHGlobal(list); }
                if (value != IntPtr.Zero) Marshal.FreeHGlobal(value);
                CloseHandle(parent);
            }
        }

        [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr size);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool UpdateProcThreadAttribute(IntPtr list, int flags, IntPtr attr, IntPtr value, IntPtr size, IntPtr prev, IntPtr ret);
        [DllImport("kernel32.dll")] static extern void DeleteProcThreadAttributeList(IntPtr list);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool CreateProcess(string app, StringBuilder cmd, IntPtr pattrs, IntPtr tattrs, bool inherit, int flags, IntPtr env, string dir, ref STARTUPINFOEX si, out PROCESS_INFORMATION pi);
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct STARTUPINFO
        {
            public int cb; public string lpReserved, lpDesktop, lpTitle;
            public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags; public short wShowWindow, cbReserved2;
            public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
        }
        [StructLayout(LayoutKind.Sequential)] struct STARTUPINFOEX { public STARTUPINFO StartupInfo; public IntPtr lpAttributeList; }
        struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

        [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(int access, bool inherit, int pid);
        [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern bool QueryFullProcessImageName(IntPtr p, int flags, StringBuilder s, ref int n);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern int GetApplicationUserModelId(IntPtr p, ref int len, StringBuilder s);
        [DllImport("psapi.dll")] public static extern bool EmptyWorkingSet(IntPtr p);

        [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
        public static extern void SHCreateItemFromParsingName(string path, IntPtr bc, [MarshalAs(UnmanagedType.LPStruct)] Guid riid, out IShellItemImageFactory item);
        [DllImport("shell32.dll")] public static extern int SHAppBarMessage(int msg, ref APPBARDATA d);
        [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int state);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern int SHQueryRecycleBin(string root, ref SHQUERYRBINFO info);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern int SHEmptyRecycleBin(IntPtr h, string root, int flags);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern int SHGetKnownFolderPath([MarshalAs(UnmanagedType.LPStruct)] Guid id, int flags, IntPtr token, out IntPtr path);
        [DllImport("ole32.dll")] public static extern void CoTaskMemFree(IntPtr p);

        [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr h);
        [DllImport("gdi32.dll")] public static extern int GetObject(IntPtr h, int size, ref BITMAP bmp);
        [StructLayout(LayoutKind.Sequential)] public struct BITMAP { public int bmType, bmWidth, bmHeight, bmWidthBytes; public short bmPlanes, bmBitsPixel; public IntPtr bmBits; }
        [StructLayout(LayoutKind.Sequential)]
        public struct BITMAPINFOHEADER { public int biSize, biWidth, biHeight; public short biPlanes, biBitCount; public int biCompression, biSizeImage, biXPelsPerMeter, biYPelsPerMeter, biClrUsed, biClrImportant; }
        [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
        [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
        [DllImport("gdi32.dll")] public static extern int GetDIBits(IntPtr dc, IntPtr bmp, int start, int lines, byte[] bits, ref BITMAPINFOHEADER bi, int usage);

        public static void NoTransitions(IntPtr h)
        {
            int one = 1; DwmSetWindowAttribute(h, 3, ref one, 4); // DWMWA_TRANSITIONS_FORCEDISABLED
        }

        public static void ToolStyle(IntPtr h, bool noActivate, bool clickThrough)
        {
            int ex = GetWindowLong(h, GWL_EXSTYLE) | WS_EX_TOOLWINDOW;
            ex &= ~WS_EX_APPWINDOW;
            if (noActivate) ex |= WS_EX_NOACTIVATE;
            if (clickThrough) ex |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
            SetWindowLong(h, GWL_EXSTYLE, ex);
        }

        public static bool Cloaked(IntPtr h)
        {
            int c;
            return DwmGetWindowAttribute(h, 14, out c, 4) == 0 && c != 0;
        }

        public static string Title(IntPtr h)
        {
            int n = GetWindowTextLength(h);
            if (n <= 0) return "";
            var sb = new StringBuilder(n + 1);
            GetWindowText(h, sb, sb.Capacity);
            return sb.ToString();
        }

        public static string ClassOf(IntPtr h)
        {
            var sb = new StringBuilder(256);
            GetClassName(h, sb, sb.Capacity);
            return sb.ToString();
        }

        public static string ProcessPath(int pid)
        {
            IntPtr p = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if (p == IntPtr.Zero) return null;
            try
            {
                var sb = new StringBuilder(1024);
                int n = sb.Capacity;
                return QueryFullProcessImageName(p, 0, sb, ref n) ? sb.ToString() : null;
            }
            finally { CloseHandle(p); }
        }

        // Store/packaged apps identify by their AppUserModelID (e.g. "SpotifyAB.SpotifyMusic_...!Spotify")
        public static string ProcessAumid(int pid)
        {
            IntPtr p = OpenProcess(0x1000, false, pid);
            if (p == IntPtr.Zero) return null;
            try
            {
                int len = 260;
                var sb = new StringBuilder(len);
                return GetApplicationUserModelId(p, ref len, sb) == 0 ? sb.ToString() : null;
            }
            finally { CloseHandle(p); }
        }

        public static RECT WorkArea(IntPtr monitor)
        {
            var mi = new MONITORINFO { cbSize = Marshal.SizeOf(typeof(MONITORINFO)) };
            GetMonitorInfo(monitor, ref mi);
            return mi.rcWork;
        }

        public static RECT MonitorArea(IntPtr monitor)
        {
            var mi = new MONITORINFO { cbSize = Marshal.SizeOf(typeof(MONITORINFO)) };
            GetMonitorInfo(monitor, ref mi);
            return mi.rcMonitor;
        }

        public static IntPtr PrimaryMonitor()
        {
            return MonitorFromPoint(new POINT(), 1);
        }

        // A game or video filling the whole screen in front
        public static bool FullscreenInFront()
        {
            IntPtr f = GetForegroundWindow();
            if (f == IntPtr.Zero) return false;
            string cls = ClassOf(f);
            if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd") return false;
            // A maximized app with a title bar also fills the screen when the taskbar auto-hides; games and F11 video have none
            if (!FullscreenStyle(GetWindowLong(f, GWL_STYLE), IsZoomed(f))) return false;
            RECT r;
            if (!GetWindowRect(f, out r)) return false;
            RECT m = MonitorArea(MonitorFromWindow(f, 2));
            if (r.Left <= m.Left && r.Top <= m.Top && r.Right >= m.Right && r.Bottom >= m.Bottom) return true;
            // A borderless game letterboxed or pillarboxed (16:9 on this 16:10 screen: bands top and bottom), never Glass's own
            int pid; GetWindowThreadProcessId(f, out pid);
            return pid != Pid && Borderless(GetWindowLong(f, GWL_STYLE), GetWindowLong(f, GWL_EXSTYLE)) && Boxed(r, m);
        }

        // No caption, no resizing frame, not a tool window: how a borderless game's window looks
        public static bool Borderless(int style, int ex)
        {
            return (style & 0x00C00000) != 0x00C00000 && (style & 0x00040000) == 0 && (ex & WS_EX_TOOLWINDOW) == 0;
        }

        // Fills the screen's full width (or height) and is centred on the other axis (2 px slack), covering at least 3/4 of it
        internal static bool Boxed(RECT r, RECT m)
        {
            long w = r.Right - r.Left, h = r.Bottom - r.Top, mw = m.Right - m.Left, mh = m.Bottom - m.Top;
            if (mw <= 0 || mh <= 0 || w * h * 4 < mw * mh * 3) return false;
            bool fullW = Math.Abs(r.Left - m.Left) <= 2 && Math.Abs(r.Right - m.Right) <= 2;
            bool fullH = Math.Abs(r.Top - m.Top) <= 2 && Math.Abs(r.Bottom - m.Bottom) <= 2;
            bool midV = r.Top >= m.Top - 2 && r.Bottom <= m.Bottom + 2 && Math.Abs((r.Top - m.Top) - (m.Bottom - r.Bottom)) <= 2;
            bool midH = r.Left >= m.Left - 2 && r.Right <= m.Right + 2 && Math.Abs((r.Left - m.Left) - (m.Right - r.Right)) <= 2;
            return (fullW && midV) || (fullH && midH);
        }

        static RECT Rc(int l, int t, int r, int b) { return new RECT { Left = l, Top = t, Right = r, Bottom = b }; }

        static bool FullscreenStyle(int style, bool maximized)
        {
            return (style & 0x00C00000) != 0x00C00000 && !(maximized && (style & 0x00040000) != 0);
        }

        public static string FullscreenCheck()
        {
            bool ok = FullscreenStyle(unchecked((int)0x80000000), false) &&
                !FullscreenStyle(0x00040000, true) && !FullscreenStyle(0x00C00000, false);
            RECT s = Rc(0, 0, 1440, 900);
            bool boxed = Boxed(Rc(0, 45, 1440, 855), s) && Boxed(Rc(180, 0, 1260, 900), s) && Borderless(0x14000000, 0) // (letterboxed GTA VI; pillarboxed)
                && !Borderless(0x14CF0000, 0) && !Borderless(0x14040000, 0) && !Borderless(0x14000000, WS_EX_TOOLWINDOW)   // (captioned, resizable, tool window)
                && !Boxed(Rc(120, 50, 1320, 850), s) && !Boxed(Rc(0, 0, 1440, 810), s) && !Boxed(Rc(0, 300, 1440, 600), s); // (1200x800 centred; top-aligned 16:9; a thin band)
            return (ok && boxed ? "PASS" : "FAIL") + " fullscreen style: a maximized resizable app keeps the desktop bar; letterboxed borderless games count";
        }

        public static string KnownFolder(Guid id)
        {
            IntPtr p;
            if (SHGetKnownFolderPath(id, 0, IntPtr.Zero, out p) != 0) return null;
            try { return Marshal.PtrToStringUni(p); }
            finally { CoTaskMemFree(p); }
        }

        // A window's own AppUserModelID: how the taskbar groups windows (Chrome sets "Chrome", for example)
        [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        internal interface IPropertyStore // (also used by JumpLists.cs and Toasts.cs)
        {
            [PreserveSig] int GetCount(out uint n);
            [PreserveSig] int GetAt(uint i, out PropKey key);
            [PreserveSig] int GetValue(ref PropKey key, out PropVariant v);
            [PreserveSig] int SetValue(ref PropKey key, ref PropVariant v);
            [PreserveSig] int Commit();
        }
        [StructLayout(LayoutKind.Sequential)] internal struct PropKey { public Guid Fmtid; public int Pid; }
        // PROPVARIANT is 24 bytes on x64; at 16 every read came back empty (window AppUserModelIDs were never seen)
        [StructLayout(LayoutKind.Explicit, Size = 24)] internal struct PropVariant { [FieldOffset(0)] public short Vt; [FieldOffset(8)] public IntPtr Ptr; [FieldOffset(8)] public long Long; }
        [DllImport("shell32.dll")] static extern int SHGetPropertyStoreForWindow(IntPtr h, ref Guid iid, out IPropertyStore store);
        [DllImport("ole32.dll")] internal static extern int PropVariantClear(ref PropVariant v);

        public static string WindowAumid(IntPtr h) { return WindowProp(h, 5); }

        // A window's System.AppUserModel.* string: 5 = ID, 3 = RelaunchIconResource, 4 = RelaunchDisplayNameResource
        // (Chrome sets 3 and 4 per profile: its badged profile icon and "Name - Chrome")
        public static string WindowProp(IntPtr h, int pid)
        {
            IPropertyStore store = null;
            try
            {
                Guid iid = typeof(IPropertyStore).GUID;
                if (SHGetPropertyStoreForWindow(h, ref iid, out store) != 0 || store == null) return null;
                var key = new PropKey { Fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), Pid = pid };
                PropVariant v;
                if (store.GetValue(ref key, out v) != 0) return null;
                string s = v.Vt == 31 ? Marshal.PtrToStringUni(v.Ptr) : null; // VT_LPWSTR
                PropVariantClear(ref v);
                return string.IsNullOrEmpty(s) ? null : s;
            }
            catch { return null; }
            finally { if (store != null) Marshal.ReleaseComObject(store); }
        }

        public static void TrimMemory()
        {
            try { EmptyWorkingSet(System.Diagnostics.Process.GetCurrentProcess().Handle); } catch { }
        }
    }
}
