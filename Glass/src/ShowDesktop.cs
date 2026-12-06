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

        public static void Start()
        {
            var corner = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
            corner.Tick += (s, e) =>
            {
                // screen off, or a fullscreen app in front (the corner does nothing over one anyway): once a second
                bool idle = !Spectrum.ScreenIsOn || Native.FullscreenInFront();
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
            bool there = p.X >= b.Right - 3 && p.X < b.Right && p.Y >= b.Top && p.Y <= b.Top + 2;
            if (!there) { inCornerSince = DateTime.MaxValue; fired = false; return; }
            if (inCornerSince == DateTime.MaxValue) inCornerSince = DateTime.UtcNow;
            // a short hold, so passing through on the way to the clock or a window's close button doesn't trigger it
            if (fired || (DateTime.UtcNow - inCornerSince).TotalMilliseconds < 250) return;
            fired = true;
            if (Glass.Focus.GameHold() != null || (Native.GetAsyncKeyState(0x01) & 0x8000) != 0) return; // (games, windowed ones too; dragging a window)
            Toggle();
        }

        // The desktop came to the front with the left button down: on release, if it was a click on empty wallpaper
        static void Clicked(IntPtr h)
        {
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
