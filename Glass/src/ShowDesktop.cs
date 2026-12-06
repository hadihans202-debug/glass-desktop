// Show desktop, the ways the user picked (Windows' own Win+D does the work, so windows come back exactly as they were):
// - Hot corner: push the mouse into the top-right corner (the empty end of the menu bar, past the clock) for a moment.
//   Again to bring the windows back.
// - Click empty wallpaper (like macOS Sonoma): a plain click on the desktop, not on an icon and not a drag-select.
//   (Windows doesn't say when the desktop is clicked while it's already in front, so windows come back with the
//   corner, Win+D or the dock.)
// - Touchpad: Windows' own 3- or 4-finger swipe down already does it (default gestures), nothing to add.
using System;
using System.Linq;
using System.Windows.Threading;

namespace Glass
{
    public static class ShowDesktop
    {
        static DateTime inCornerSince = DateTime.MaxValue;
        static bool fired;
        static string held; // the corner the mouse is in

        // Hot corners (Settings > Desktop): each corner of the main screen does one thing after a short hold (macOS).
        // Top right shows the desktop unless changed; the others are off.
        public static readonly string[] Acts = { "off", "desktop", "mission", "apps", "nc", "lock", "screenoff" };
        public static readonly string[] ActNames = { "Off", "Desktop", "Mission Control", "Apps", "Notifications", "Lock", "Screen off" };
        public static string Action(string corner) { return Settings.Get("corner_" + corner, corner == "tr" ? "desktop" : "off"); }

        public static void Start()
        {
            var corner = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
            corner.Tick += (s, e) =>
            {
                // screen off: once a second (over a fullscreen app Corner() is already cheap and does nothing)
                bool idle = !Spectrum.ScreenIsOn;
                var want = TimeSpan.FromMilliseconds(idle ? 1000 : 80);
                if (corner.Interval != want) corner.Interval = want;
                if (!idle) Corner();
            };
            corner.Start();
            Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) Clicked(h); };
        }

        public static void Toggle() { MenuBar.Keys(0x5B, 0x44); } // Win+D

        static void Corner()
        {
            POINT p;
            if (!Native.GetCursorPos(out p)) return;
            var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            string c = CornerAt(p.X, p.Y, b.Left, b.Top, b.Right, b.Bottom);
            string act = c == null ? "off" : Action(c);
            if (act == "off") { inCornerSince = DateTime.MaxValue; fired = false; held = null; return; }
            if (c != held) { held = c; inCornerSince = DateTime.UtcNow; fired = false; }
            // a short hold, so passing through on the way to the clock or a window's close button doesn't trigger it
            if (fired || (DateTime.UtcNow - inCornerSince).TotalMilliseconds < 250) return;
            fired = true;
            if (Glass.Focus.GameHold() != null || (Native.GetAsyncKeyState(0x01) & 0x8000) != 0) return; // (games, windowed ones too; dragging a window)
            Run(act);
        }

        // "tl", "tr", "bl", "br", or null: within 3 px of a side and 2-3 px of the top / bottom
        public static string CornerAt(int x, int y, int l, int t, int r, int bottom)
        {
            bool left = x >= l && x < l + 3, right = x >= r - 3 && x < r, top = y >= t && y <= t + 2, low = y >= bottom - 3 && y < bottom;
            return top && left ? "tl" : top && right ? "tr" : low && left ? "bl" : low && right ? "br" : null;
        }

        static void Run(string act)
        {
            switch (act)
            {
                case "desktop": Toggle(); break;
                case "mission": MissionControl.Toggle(); break;
                case "apps": App.Launchpad.Toggle(); break;
                case "nc": if (MenuBar.Current != null) MenuBar.Current.Open("nc"); break;
                case "lock": Native.LockWorkStation(); break;
                case "screenoff": if (MenuBar.Current != null) Native.PostMessage(MenuBar.Current.Handle, 0x112, new IntPtr(0xF170), new IntPtr(2)); break; // WM_SYSCOMMAND SC_MONITORPOWER off
            }
        }

        // --shot: the corners, and the menu bar clock with seconds
        public static string Check()
        {
            bool ok = CornerAt(0, 0, 0, 0, 1920, 1080) == "tl" && CornerAt(1919, 1, 0, 0, 1920, 1080) == "tr" && CornerAt(1, 1079, 0, 0, 1920, 1080) == "bl" &&
                CornerAt(1918, 1078, 0, 0, 1920, 1080) == "br" && CornerAt(960, 0, 0, 0, 1920, 1080) == null && CornerAt(1919, 540, 0, 0, 1920, 1080) == null;
            var t = new DateTime(2026, 12, 7, 14, 5, 9);
            ok &= MenuBar.ClockText(t, true, true) == "14:05:09" && MenuBar.ClockText(t, false, true) == "14:05";
            return (ok ? "PASS" : "FAIL") + " hot corners and clock text";
        }

        // The desktop came to the front with the left button down: on release, if it was a click on empty wallpaper
        static void Clicked(IntPtr h)
        {
            if (!Settings.On("wallpaper_click", true)) return; // (Settings > Desktop)
            string cls = Native.ClassOf(h);
            if (cls != "Progman" && cls != "WorkerW") return;
            if ((Native.GetAsyncKeyState(0x01) & 0x8000) == 0 || (Native.GetAsyncKeyState(0x02) & 0x8000) != 0) return; // left click only
            POINT down;
            Native.GetCursorPos(out down);
            DateTime began = DateTime.UtcNow;
            var wait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(30) };
            wait.Tick += (s, e) =>
            {
                if ((Native.GetAsyncKeyState(0x01) & 0x8000) != 0) { if ((DateTime.UtcNow - began).TotalSeconds > 1.5) wait.Stop(); return; } // held: not a click
                wait.Stop();
                POINT up;
                Native.GetCursorPos(out up);
                if (Math.Abs(up.X - down.X) > 5 || Math.Abs(up.Y - down.Y) > 5) return; // a drag-select
                if (IconSelected()) return; // clicked an icon (the click selected it)
                if (Glass.Windows.List().Any(w => !Native.IsIconic(w.Handle))) Toggle();
            };
            wait.Start();
        }

        // Clicking empty space deselects every desktop icon, clicking an icon selects it: the selection tells them apart
        static bool IconSelected()
        {
            IntPtr list = IntPtr.Zero;
            Native.EnumWindows((w, l) =>
            {
                IntPtr view = Native.FindWindowEx(w, IntPtr.Zero, "SHELLDLL_DefView", null);
                if (view != IntPtr.Zero) { list = Native.FindWindowEx(view, IntPtr.Zero, "SysListView32", null); return false; }
                return true;
            }, IntPtr.Zero);
            if (list == IntPtr.Zero) return false;
            IntPtr count;
            Native.SendMessageTimeout(list, 0x1032, IntPtr.Zero, IntPtr.Zero, 2, 200, out count); // LVM_GETSELECTEDCOUNT
            return count.ToInt64() > 0;
        }
    }
}
