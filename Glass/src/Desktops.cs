// Virtual desktops, for Mission Control's strip. Only Windows' documented parts: the list of desktops and which is current
// (the shell's registry keys), which desktop a window is on (IVirtualDesktopManager), and the shell's own keys to switch or
// add one (Win+Ctrl+Left / Right / D). Moving a window to another desktop has no safe public call (it works only for the
// caller's own windows), so the strip does not offer it; the undocumented interface changes with every Windows build.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32;

namespace Glass
{
    public class DeskWin { public IntPtr Handle; public System.Windows.Rect Box; public string Exe, Aumid; }

    public static class Desktops
    {
        [ComImport, Guid("a5cd92ff-29be-454c-8d04-d82879fb3f1b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IVirtualDesktopManager
        {
            [PreserveSig] int IsWindowOnCurrentVirtualDesktop(IntPtr h, out bool on);
            [PreserveSig] int GetWindowDesktopId(IntPtr h, out Guid id);
            [PreserveSig] int MoveWindowToDesktop(IntPtr h, ref Guid id);
        }
        [ComImport, Guid("aa509086-5ca9-4c25-8f95-589d3c07b48a")] class VirtualDesktopManager { }

        const string Reg = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

        // The desktops in order; empty when Windows doesn't say
        public static List<Guid> All()
        {
            var list = new List<Guid>();
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(Reg))
                {
                    if (k == null) return list;
                    var ids = k.GetValue("VirtualDesktopIDs") as byte[];
                    if (ids != null) for (int i = 0; i + 16 <= ids.Length; i += 16) list.Add(new Guid(ids.Skip(i).Take(16).ToArray()));
                    if (list.Count == 0 && CurrentId() != Guid.Empty) list.Add(CurrentId()); // (one desktop: Windows keeps no list yet)
                }
            }
            catch (Exception e) { Log.Write(e); }
            return list;
        }

        static Guid CurrentId()
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(Reg))
                {
                    var b = k != null ? k.GetValue("CurrentVirtualDesktop") as byte[] : null;
                    return b != null && b.Length == 16 ? new Guid(b) : Guid.Empty;
                }
            }
            catch { return Guid.Empty; }
        }

        public static Guid Current(List<Guid> all)
        {
            Guid c = CurrentId();
            return all.Contains(c) ? c : all.Count > 0 && c == Guid.Empty ? all[0] : c;
        }

        static IVirtualDesktopManager manager;

        public static Guid Of(IntPtr h)
        {
            try
            {
                if (manager == null) manager = (IVirtualDesktopManager)new VirtualDesktopManager();
                Guid id;
                return manager.GetWindowDesktopId(h, out id) == 0 ? id : Guid.Empty;
            }
            catch { return Guid.Empty; }
        }

        // The windows on the other desktops (they are cloaked, so Windows.List() leaves them out), in front-to-back order
        public static Dictionary<Guid, List<DeskWin>> Others(Guid current)
        {
            var res = new Dictionary<Guid, List<DeskWin>>();
            int self = Native.Pid;
            Native.EnumWindows((h, l) =>
            {
                if (!Native.IsWindowVisible(h) || !Native.Cloaked(h) || Native.IsIconic(h) || Native.GetWindowTextLength(h) == 0) return true;
                int ex = Native.GetWindowLong(h, Native.GWL_EXSTYLE);
                if (Native.GetWindow(h, 4) != IntPtr.Zero && (ex & Native.WS_EX_APPWINDOW) == 0) return true;
                if ((ex & Native.WS_EX_TOOLWINDOW) != 0 && (ex & Native.WS_EX_APPWINDOW) == 0) return true;
                string cls = Native.ClassOf(h);
                if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Windows.UI.Core.CoreWindow") return true;
                Guid d = Of(h);
                if (d == Guid.Empty || d == current) return true;
                RECT r;
                if (Native.DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(RECT))) != 0 || r.Width <= 0) return true;
                int pid; Native.GetWindowThreadProcessId(h, out pid);
                if (pid == self) return true;
                List<DeskWin> list;
                if (!res.TryGetValue(d, out list)) res[d] = list = new List<DeskWin>();
                if (list.Count < 8) list.Add(new DeskWin { Handle = h, Box = new System.Windows.Rect(r.Left, r.Top, r.Width, r.Height), Exe = Native.ProcessPath(pid), Aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid) });
                return true;
            }, IntPtr.Zero);
            return res;
        }

        // The shell's own shortcuts (a few ms apart so Explorer keeps up). delta: desktops to the right (negative: left); add: a new one
        static readonly object gate = new object(); // (two quick switches must not mix their key presses: the bare arrows would reach the focused window)

        public static void Go(int delta, bool add)
        {
            ThreadPool.QueueUserWorkItem(_ =>
            {
              lock (gate)
              {
                const byte Win = 0x5B, Ctrl = 0x11;
                Key(Win, false); Key(Ctrl, false);
                if (add) { Key(0x44, false); Key(0x44, true); }
                else for (int i = 0; i < Math.Abs(delta); i++) { byte k = (byte)(delta < 0 ? 0x25 : 0x27); Key(k, false); Key(k, true); Thread.Sleep(90); }
                Key(Ctrl, true); Key(Win, true);
              }
            });
        }

        static void Key(byte vk, bool up) { AppMenus.Key(vk, up ? 2 : 0); Thread.Sleep(15); } // (AppMenus.Key marks the arrows and Win as extended keys)
    }
}
