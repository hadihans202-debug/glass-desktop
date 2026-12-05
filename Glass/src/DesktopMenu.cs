// Desktop right-click: Nilesoft Shell (imports\glass.nss) adds Glass items to the desktop's own context menu, each
// running "Glass.exe --do <verb>" as you. That short-lived copy hands the verb to the running Glass through
// WM_COPYDATA to a message-only window and exits. No injection into Explorer, no mouse hook.
using System;
using System.Runtime.InteropServices;
using System.Windows.Interop;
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
            IntPtr list = IntPtr.Zero;
            Native.EnumWindows((w, l) =>
            {
                string c = Native.ClassOf(w);
                if (c != "Progman" && c != "WorkerW") return true; // (an old-style file dialog has the same list view)
                IntPtr view = Native.FindWindowEx(w, IntPtr.Zero, "SHELLDLL_DefView", null);
                if (view != IntPtr.Zero) { list = Native.FindWindowEx(view, IntPtr.Zero, "SysListView32", null); return false; }
                return true;
            }, IntPtr.Zero);
            IntPtr r;
            if (list != IntPtr.Zero) Native.SendMessageTimeout(list, 0x1016, IntPtr.Zero, IntPtr.Zero, 2, 500, out r);
        }
    }
}
