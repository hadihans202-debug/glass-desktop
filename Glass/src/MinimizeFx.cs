// Minimize into the dock: when a window minimizes, its live picture (a DWM thumbnail, drawn by Windows
// itself) shrinks and flies into its dock icon; clicking the icon flies it back out before it restores.
// No hooks into other apps: Windows tells us about minimizes through WinEvent notifications.
// While this is on, Windows' own minimize/maximize animation is turned off (it's put back when turned off).
// The animation window exists only while something is flying, so it costs no memory the rest of the time.
using System;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;

namespace Glass
{
    public static class MinimizeFx
    {
        public static bool Enabled;
        static bool hooked;
        static Flight flight;

        public static void Start()
        {
            if (Enabled) return;
            Enabled = true;
            SetWindowsAnimation(false);
            SetWindowFx(false);
            if (hooked) return;
            hooked = true;
            Events.Raised += (ev, h) => { if (Enabled && ev == Native.EVENT_SYSTEM_MINIMIZESTART) OnMinimize(h); };
        }

        public static void Stop()
        {
            if (!Enabled) return;
            Enabled = false;
            SetWindowsAnimation(true);
            SetWindowFx(true);
        }

        // Windows' "Animate windows when minimizing and maximizing"
        static void SetWindowsAnimation(bool on)
        {
            var ai = new ANIMATIONINFO { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(ANIMATIONINFO)) };
            if (!on)
            {
                Native.SystemParametersInfo(0x48, ai.cbSize, ref ai, 0); // SPI_GETANIMATION
                if (Settings.Get("orig_minanimate", "") == "") Settings.Set("orig_minanimate", ai.iMinAnimate.ToString());
                if (ai.iMinAnimate == 0) return;
                ai.iMinAnimate = 0;
            }
            else
            {
                string orig = Settings.Get("orig_minanimate", "1");
                ai.iMinAnimate = orig == "0" ? 0 : 1;
                Settings.Set("orig_minanimate", "");
            }
            // Turning it off is only broadcast, not saved: if Glass is killed, the user's own setting comes back at sign-in
            Native.SystemParametersInfo(0x49, ai.cbSize, ref ai, on ? 3 : 2); // SPI_SETANIMATION, (save +) broadcast
        }

        // WindowFX's own minimize/restore effects would play on top of ours (applies after WindowFX restarts).
        // Their own values are kept and put back; on: nothing to put back if Glass never turned them off
        public static void SetWindowFx(bool on)
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(@"Software\Stardock\WindowFX4\WFX.ini\GLOBAL", true))
                {
                    if (k == null) return;
                    string kept = Settings.Get("orig_wfx", "");
                    if (on)
                    {
                        if (kept == "") return;
                        string[] v = kept.Split(',');
                        k.SetValue("CustomMinimizeAnim", v[0]);
                        k.SetValue("CustomRestoreAnim", v.Length > 1 ? v[1] : v[0]);
                        Settings.Set("orig_wfx", "");
                        return;
                    }
                    if (kept == "") Settings.Set("orig_wfx", (k.GetValue("CustomMinimizeAnim") ?? "1") + "," + (k.GetValue("CustomRestoreAnim") ?? "1"));
                    k.SetValue("CustomMinimizeAnim", "0");
                    k.SetValue("CustomRestoreAnim", "0");
                }
            }
            catch (Exception e) { Log.Write(e); }
        }

        static void OnMinimize(IntPtr h)
        {
            // The dock may be slid away (a maximized window covered it): the window still flies to its spot
            if (App.Dock == null || App.Dock.Off || Glass.Focus.Fullscreen()) return;
            Rect from = NormalRect(h);
            if (from.IsEmpty || from.Width < 80) return;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid), aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid);
            Rect to = App.Dock.IconRectFor(exe, aumid);
            if (to.IsEmpty) to = DockCenter();
            Fly(h, from, to, false, null);
        }

        public static void RestoreFromDock(IntPtr h, Rect icon)
        {
            Rect to = NormalRect(h);
            if (to.IsEmpty || icon.IsEmpty) { Glass.Windows.Activate(h); return; }
            Fly(h, icon, to, true, () => Glass.Windows.Activate(h));
        }

        static void Fly(IntPtr h, Rect from, Rect to, bool restoring, Action done)
        {
            if (flight != null) flight.End();
            flight = new Flight(h, from, to, restoring, done);
        }

        // Where the window sits when not minimized, in screen pixels
        static Rect NormalRect(IntPtr h)
        {
            var wp = new WINDOWPLACEMENT { length = System.Runtime.InteropServices.Marshal.SizeOf(typeof(WINDOWPLACEMENT)) };
            if (!Native.GetWindowPlacement(h, ref wp)) return Rect.Empty;
            RECT work = Native.WorkArea(Native.MonitorFromWindow(h, 2));
            if (!Native.IsIconic(h) && wp.showCmd != 2)
            {
                RECT live;
                if (Native.DwmGetWindowAttribute(h, 9, out live, System.Runtime.InteropServices.Marshal.SizeOf(typeof(RECT))) == 0 && live.Width > 0)
                    return new Rect(live.Left, live.Top, live.Width, live.Height);
            }
            if ((wp.flags & 2) != 0) return new Rect(work.Left, work.Top, work.Width, work.Height); // restores to maximized
            RECT r = wp.rcNormal; // workspace coordinates
            return new Rect(r.Left + work.Left, r.Top + work.Top, r.Width, r.Height);
        }

        // A side dock turns the genie on its side: worked out as for a bottom dock in coordinates where the dock's
        // edge is down (left dock: x,y -> y,-x; right dock: x,y -> y,x), then turned Back
        internal static Rect Turn(Rect r, int side)
        {
            if (side == 0) return r;
            return new Rect(r.Top, side > 0 ? r.Left : -r.Right, r.Height, r.Width);
        }

        internal static Rect Back(Rect r, int side)
        {
            if (side == 0) return r;
            return new Rect(side > 0 ? r.Top : -r.Bottom, r.Left, r.Height, r.Width);
        }

        // The middle of the dock, for an app it doesn't show: an icon-sized spot just in from its screen edge
        static Rect DockCenter()
        {
            double dpi = App.SystemDpi, s = Dock.IconSize * dpi, inset = 60 * Dock.Unit * dpi;
            double w = SystemParameters.PrimaryScreenWidth * dpi, hgt = SystemParameters.PrimaryScreenHeight * dpi;
            if (Dock.Side == 0) return new Rect(w / 2 - s / 2, hgt - inset, s, s);
            return new Rect(Dock.Side < 0 ? inset - s : w - inset, hgt / 2 - s / 2, s, s);
        }

        // One flight: a bare, click-through window just big enough for the path (no WPF content, so no
        // drawing surface), with Windows drawing the window's live thumbnail into it. Destroyed when done.
        class Flight
        {
            readonly HwndSource host;
            IntPtr thumb;
            readonly DateTime start = DateTime.UtcNow;
            readonly Rect from, to, box; // from/to turned so the dock's edge is down (see Turn); box on screen
            readonly int side = Dock.Side;
            readonly bool restoring;
            Action done;
            bool ended;
            const double Ms = 330;

            public Flight(IntPtr source, Rect a, Rect b, bool restore, Action after)
            {
                from = Turn(a, side); to = Turn(b, side); restoring = restore; done = after;
                box = Rect.Union(a, b);
                var p = new HwndSourceParameters("GlassFlight")
                {
                    WindowStyle = unchecked((int)0x80000000),                       // WS_POPUP (shown below without activating)
                    ExtendedWindowStyle = 0x80 | 0x8000000 | 0x20 | 0x80000 | 0x8,   // tool, no-activate, transparent, layered, topmost
                    PositionX = (int)box.Left, PositionY = (int)box.Top, Width = (int)Math.Ceiling(box.Width), Height = (int)Math.Ceiling(box.Height),
                    UsesPerPixelOpacity = false
                };
                host = new HwndSource(p);
                IntPtr h = host.Handle;
                Native.SetLayeredWindowAttributes(h, 0, 0, 1);   // colour key black: the empty window is see-through
                var m = new MARGINS { L = -1, R = -1, T = -1, B = -1 };
                Native.DwmExtendFrameIntoClientArea(h, ref m);
                Native.NoTransitions(h);
                int corner = 1; Native.DwmSetWindowAttribute(h, 33, ref corner, 4);
                int none = unchecked((int)0xFFFFFFFE); Native.DwmSetWindowAttribute(h, 34, ref none, 4);
                if (Native.DwmRegisterThumbnail(h, source, out thumb) != 0) { End(); return; }
                Step(0);
                Native.ShowWindow(h, 4); // SW_SHOWNOACTIVATE
                CompositionTarget.Rendering += Frame;
            }

            void Frame(object s, EventArgs e)
            {
                double t = Math.Min(1, (DateTime.UtcNow - start).TotalMilliseconds / Ms);
                Step(t);
                if (t >= 1) End();
                else if (restoring && t >= 0.82 && done != null) { Action a = done; done = null; a(); }
            }

            // Genie-ish: the window narrows faster than it lowers and its bottom edge rushes to the icon
            void Step(double t)
            {
                double p = t < 0.5 ? 4 * t * t * t : 1 - Math.Pow(-2 * t + 2, 3) / 2; // ease in-out
                double pw = restoring ? 1 - Math.Pow(1 - t, 2.2) : Math.Pow(t, 0.7);
                double ph = restoring ? 1 - Math.Pow(1 - t, 1.6) : Math.Pow(t, 1.25);
                double w = Lerp(from.Width, to.Width, pw), h = Lerp(from.Height, to.Height, ph);
                double cx = Lerp(from.Left + from.Width / 2, to.Left + to.Width / 2, p);
                double bottom = Lerp(from.Bottom, to.Bottom, restoring ? p : Math.Pow(t, 0.8));
                Rect s = Back(new Rect(cx - w / 2, bottom - h, w, h), side);
                var r = new RECT { Left = (int)(s.Left - box.Left), Right = (int)(s.Right - box.Left), Top = (int)(s.Top - box.Top), Bottom = (int)(s.Bottom - box.Top) };
                byte alpha = (byte)(restoring ? Lerp(150, 255, p) : Lerp(255, 110, p));
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = 0x1 | 0x4 | 0x8 | 0x10, rcDestination = r, opacity = alpha, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(thumb, ref props);
            }

            public void End()
            {
                if (ended) return;
                ended = true;
                CompositionTarget.Rendering -= Frame;
                if (thumb != IntPtr.Zero) { Native.DwmUnregisterThumbnail(thumb); thumb = IntPtr.Zero; }
                host.Dispose();
                if (done != null) { Action a = done; done = null; a(); }
                if (flight == this) flight = null;
            }

            static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
        }
    }
}
