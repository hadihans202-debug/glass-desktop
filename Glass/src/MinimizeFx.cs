// Minimize into the dock: when a window minimizes, its live picture (a DWM thumbnail, drawn by Windows
// itself) shrinks and flies into its dock icon; clicking the icon flies it back out before it restores.
// No hooks into other apps: Windows tells us about minimizes through WinEvent notifications.
// While this is on, Windows' own minimize/maximize animation is turned off (it's put back when turned off).
// The animation window has no drawing surface (see Host), so it costs no memory, flying or not.
using System;
using System.Diagnostics;
using System.Windows;
using System.Windows.Threading;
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
            if (flight != null) flight.End();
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
            if (!Motion.On("minimize")) { if (done != null) done(); return; } // (Settings > Animations: no genie, the window just goes / comes back)
            var next = new Flight(from, to, restoring, done);
            flight = next;
            next.Start(h);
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

        // The window flights are drawn in: a plain one with no drawing surface at all (WS_EX_NOREDIRECTIONBITMAP), so it
        // is see-through by nature and costs no memory; Windows draws only the thumbnail into it. Made once and kept
        // hidden: a new WPF window per flight took a few frames to come up, and the minimized window was gone meanwhile
        // (the desktop flashed, then the window popped back to fly). Earlier a layered black-keyed one showed as a black box.
        // (Not click-through: clicks in a flight's 300 ms land on it. shortcut: fine for a flight; pass them on if missed)
        delegate IntPtr WndProc(IntPtr h, int msg, IntPtr w, IntPtr l);
        [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
        struct WNDCLASSEX { public int cbSize, style; public WndProc lpfnWndProc; public int cbClsExtra, cbWndExtra; public IntPtr hInstance, hIcon, hCursor, hbrBackground; public string lpszMenuName, lpszClassName; public IntPtr hIconSm; }
        [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] static extern ushort RegisterClassEx(ref WNDCLASSEX c);
        [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] static extern IntPtr CreateWindowEx(int ex, string cls, string name, int style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);
        [System.Runtime.InteropServices.DllImport("user32.dll")] static extern IntPtr DefWindowProc(IntPtr h, int msg, IntPtr w, IntPtr l);
        [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);
        static WndProc hostProc; // (kept: Windows calls it)
        static IntPtr host;
        static IntPtr Host()
        {
            if (host != IntPtr.Zero && Native.IsWindow(host)) return host;
            if (hostProc == null)
            {
                hostProc = DefWindowProc;
                var wc = new WNDCLASSEX { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(WNDCLASSEX)), lpfnWndProc = hostProc, hInstance = GetModuleHandle(null), lpszClassName = "GlassFlight" };
                if (RegisterClassEx(ref wc) == 0) Log.Write("minimize: flight class not registered " + System.Runtime.InteropServices.Marshal.GetLastWin32Error());
            }
            // tool, no-activate, topmost, no redirection bitmap; WS_POPUP
            host = CreateWindowEx(0x80 | 0x8000000 | 0x8 | 0x200000, "GlassFlight", "", unchecked((int)0x80000000), 0, 0, 1, 1, IntPtr.Zero, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
            if (host == IntPtr.Zero) return IntPtr.Zero;
            Native.NoTransitions(host);
            int corner = 1; Native.DwmSetWindowAttribute(host, 33, ref corner, 4);                  // not rounded
            int none = unchecked((int)0xFFFFFFFE); Native.DwmSetWindowAttribute(host, 34, ref none, 4); // no border
            return host;
        }

        class Flight
        {
            IntPtr thumb;
            readonly Stopwatch clock = new Stopwatch();
            readonly DispatcherTimer frames = new DispatcherTimer(DispatcherPriority.Render);
            readonly double frameMs = 1000.0 / App.AnimFps;
            double nextFrame;
            bool landed;
            readonly Rect from, to, box; // from/to turned so the dock's edge is down (see Turn); box on screen
            readonly int side = Dock.Side;
            readonly bool restoring;
            Action done;
            bool ended;
            readonly double Ms; // the picked look: 300 ms in, 270 ms back out, as macOS (450 / 400 felt slow); Classic 240

            public Flight(Rect a, Rect b, bool restore, Action after)
            {
                from = Turn(a, side); to = Turn(b, side); restoring = restore; done = after;
                Ms = Motion.Rich("minimize") ? Motion.Ms("minimize", restore ? 270 : 300) : 240;
                Rect u = Rect.Union(a, b); // (whole pixels: the host sits at these, and the picture is placed relative to them)
                box = new Rect(Math.Floor(u.Left), Math.Floor(u.Top), Math.Ceiling(u.Right) - Math.Floor(u.Left), Math.Ceiling(u.Bottom) - Math.Floor(u.Top));
            }

            public void Start(IntPtr source)
            {
                IntPtr h = Host();
                if (h == IntPtr.Zero || Native.DwmRegisterThumbnail(h, source, out thumb) != 0) { End(); return; }
                Step(0);
                Native.SetWindowPos(h, Native.HWND_TOPMOST, (int)box.Left, (int)box.Top, (int)Math.Ceiling(box.Width), (int)Math.Ceiling(box.Height), Native.SWP_NOACTIVATE | Native.SWP_SHOWWINDOW);
                // The thumbnail is drawn by DWM. WPF can throttle its own Rendering callbacks
                // to 32 Hz before another visual starts animating, especially on the first flight.
                // A 16 ms dispatcher timer often rounds up to two 15.6 ms Windows ticks.
                // Wake within one tick and use the monotonic clock for the selected frame rate.
                frames.Interval = TimeSpan.FromMilliseconds(8);
                nextFrame = frameMs;
                frames.Tick += Frame;
                clock.Start();
                frames.Start();
            }

            // Restoring: the picture lands exactly on the window, the window is restored under it, and the picture stays
            // a moment while the window draws (ending at once, or restoring earlier, showed a gap or a double image)
            void Frame(object s, EventArgs e)
            {
                if (landed) { End(); return; }
                double elapsed = clock.Elapsed.TotalMilliseconds;
                if (elapsed < Ms && elapsed < nextFrame - frameMs / 4) return;
                nextFrame = Math.Max(nextFrame + frameMs, elapsed + frameMs / 2);
                double t = Math.Min(1, elapsed / Ms);
                if (t < 1) { Step(t); return; }
                Step(1);
                if (!restoring || done == null) { End(); return; }
                landed = true;
                frames.Interval = TimeSpan.FromMilliseconds(70);
                Action a = done; done = null; a();
            }

            void Step(double t)
            {
                // Restoring is the minimize played backwards (as macOS): the same path, from the icon
                double a; Rect s = Back(Genie(restoring ? to : from, restoring ? from : to, restoring ? 1 - t : t, out a), side);
                var r = new RECT { Left = (int)Math.Round(s.Left - box.Left), Right = (int)Math.Round(s.Right - box.Left), Top = (int)Math.Round(s.Top - box.Top), Bottom = (int)Math.Round(s.Bottom - box.Top) };
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = 0x1 | 0x4 | 0x8 | 0x10, rcDestination = r, opacity = (byte)a, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(thumb, ref props);
            }

            public void End()
            {
                if (ended) return;
                ended = true;
                frames.Stop();
                frames.Tick -= Frame;
                if (thumb != IntPtr.Zero) { Native.DwmUnregisterThumbnail(thumb); thumb = IntPtr.Zero; }
                if (host != IntPtr.Zero) Native.ShowWindow(host, 0); // hidden till the next flight
                if (done != null) { Action a = done; done = null; a(); }
                if (flight == this) flight = null;
            }

        }

        // Genie-ish, s = 0 the window .. 1 the icon (dock edge down): it narrows first, then its bottom heads for the
        // icon, then it flattens, in overlapping stages. Every stage eases in and out, so nothing starts or stops
        // with a jolt (the old power curves started at full speed: a jump on the first frame); a fade only at the end.
        internal static Rect Genie(Rect win, Rect icon, double s, out double alpha)
        {
            double w = Lerp(win.Width, icon.Width, Stage(s, 0, 0.7)), h = Lerp(win.Height, icon.Height, Stage(s, 0.25, 1));
            double cx = Lerp(win.Left + win.Width / 2, icon.Left + icon.Width / 2, Stage(s, 0, 0.85));
            double bottom = Lerp(win.Bottom, icon.Bottom, Stage(s, 0.1, 1));
            alpha = Lerp(255, 130, Stage(s, 0.55, 1));
            return new Rect(cx - w / 2, bottom - h, w, h);
        }

        static double Stage(double s, double a, double b)
        {
            double x = Math.Max(0, Math.Min(1, (s - a) / (b - a)));
            return x < 0.5 ? 4 * x * x * x : 1 - Math.Pow(-2 * x + 2, 3) / 2; // ease in-out
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }

        // --desktop check: the path starts on the window, ends on the icon, and no edge moves more between two close
        // moments than the steepest stage allows (no jumps), for a full-screen window into a dock icon
        internal static string Check()
        {
            Rect win = new Rect(0, 84, 2880, 1716), icon = new Rect(1400, 1700, 96, 96);
            double a0, a1; Rect r0 = Genie(win, icon, 0, out a0), r1 = Genie(win, icon, 1, out a1);
            bool ends = r0 == win && r1 == icon && a0 == 255 && Math.Abs(a1 - 130) < 1e-9;
            double worst = 0, ds = 0.001; Rect prev = r0;
            for (double s = ds; s <= 1 + 1e-9; s += ds)
            {
                double al; Rect r = Genie(win, icon, Math.Min(1, s), out al);
                worst = Math.Max(worst, Math.Max(Math.Max(Math.Abs(r.Left - prev.Left), Math.Abs(r.Right - prev.Right)), Math.Max(Math.Abs(r.Top - prev.Top), Math.Abs(r.Bottom - prev.Bottom))));
                prev = r;
            }
            // Ease in-out cubic peaks at 3x its stage's average speed; an edge moves with at most two stages at once
            double side = (win.Width - icon.Width) / 2 / 0.7 + Math.Abs(win.Left + win.Width / 2 - icon.Left - icon.Width / 2) / 0.85;
            double top = (win.Height - icon.Height) / 0.75 + Math.Abs(win.Bottom - icon.Bottom) / 0.9;
            double limit = 3 * Math.Max(side, top) * ds * 1.02;
            return (ends && worst <= limit ? "PASS" : "FAIL") + " minimize genie: starts on the window, ends on the icon, smooth (largest step " + worst.ToString("0.0") + " px per 0.1%, limit " + limit.ToString("0.0") + ")";
        }
    }
}
