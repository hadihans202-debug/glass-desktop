// The shut-down confirm sheet (owner approved, round 5): a glass sheet in the middle of a dimmed screen, worded for what
// it does (Log out, Restart, Shut down, Update and restart, Update and shut down), a 30 s countdown bar, Cancel / Esc.
// It lists apps that may have unsaved work (a window title starting with '*' or '●') with a Show button that cancels and
// brings that window to the front. When Windows has an update staged (read off the UI thread from the RebootRequired
// and Orchestrator keys) Restart and Shut Down offer the update variant first (InitiateShutdown with
// SHUTDOWN_INSTALL_UPDATES), the plain one beside it. The dim is a plain black window faded by DWM (layered alpha: no
// WPF redraw per frame); the bar is one render-thread scale animation. Titles are shown, never logged.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public static class PowerSheet
    {
        public enum Kind { LogOut, Restart, ShutDown }
        internal const int Seconds = 30;
        static Sheet open;

        // useUpdate false: the plain restart / shut down even with an update staged (the logo menu's right-click)
        public static void Show(Kind kind) { Show(kind, true); }
        public static void Show(Kind kind, bool useUpdate)
        {
            if (open != null) { open.Activate(); return; }
            ThreadPool.QueueUserWorkItem(_ =>
            {
                bool update = false;
                var unsaved = new List<AppWindow>();
                try
                {
                    update = useUpdate && kind != Kind.LogOut && UpdateStaged();
                    unsaved = Windows.List().Where(w => LooksUnsaved(w.Title)).Take(5).ToList();
                }
                catch (Exception e) { Log.Write(e); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { if (open == null) { open = new Sheet(kind, update, unsaved); open.Begin(); } }));
            });
        }

        // ---- wording

        internal static string Verb(Kind k, bool update)
        {
            if (k == Kind.LogOut) return "Log Out";
            string v = k == Kind.Restart ? "Restart" : "Shut Down";
            return update ? "Update and " + (k == Kind.Restart ? "Restart" : "Shut Down") : v;
        }
        internal static string Title(Kind k, bool update)
        {
            if (k == Kind.LogOut) return "Log out now?";
            return (update ? "Update and " + (k == Kind.Restart ? "restart" : "shut down") : k == Kind.Restart ? "Restart" : "Shut down") + " now?";
        }
        internal static string Countdown(Kind k, bool update, int s)
        {
            string what = k == Kind.LogOut ? "You'll be logged out" : k == Kind.Restart ? (update ? "Your PC will install updates and restart" : "Your PC will restart") : (update ? "Your PC will install updates and shut down" : "Your PC will shut down");
            return what + " in " + s + (s == 1 ? " second." : " seconds.");
        }
        internal static bool LooksUnsaved(string title) { return !string.IsNullOrEmpty(title) && (title[0] == '*' || title[0] == '●'); } // ('*' Notepad, Office, most editors; '●' VS Code)

        // ---- a staged update (pool thread)

        internal static bool Staged(bool rebootRequired, int flyout, int enhanced) { return rebootRequired || (enhanced == 1 && flyout != 0); }

        // The logo menu's power buttons say "Update and restart" from this (read on a pool thread as the menu opens)
        internal static bool LastStaged;
        internal static void ReadStaged() { LastStaged = UpdateStaged(); }

        static bool UpdateStaged()
        {
            try
            {
                bool required;
                using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired")) required = k != null;
                int flyout = 0, enhanced = 0;
                using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\WindowsUpdate\Orchestrator"))
                    if (k != null) { flyout = k.GetValue("ShutdownFlyoutOptions") as int? ?? 0; enhanced = k.GetValue("EnhancedShutdownEnabled") as int? ?? 0; }
                return Staged(required, flyout, enhanced);
            }
            catch (Exception e) { Log.Write(e); return false; }
        }

        // ---- doing it (pool thread)

        static void Run(Kind k, bool update)
        {
            Log.Write("power: " + Verb(k, update));
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    if (k == Kind.LogOut) { if (!ExitWindowsEx(0, 0x80000000)) Shutdown("/l"); return; } // EWX_LOGOFF, planned
                    Privilege("SeShutdownPrivilege");
                    uint flags = (k == Kind.Restart ? 0x4u : 0x8u) | (update ? 0x40u : 0u); // SHUTDOWN_RESTART / _POWEROFF, _INSTALL_UPDATES
                    uint r = InitiateShutdownW(null, null, 0, flags, 0x80000000);
                    if (r != 0) { Log.Write("power: InitiateShutdown said " + r); Shutdown(k == Kind.Restart ? "/r /t 0" : "/s /t 0"); }
                }
                catch (Exception e) { Log.Write(e); }
            });
        }

        static void Shutdown(string args)
        {
            using (var p = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(System.IO.Path.Combine(Environment.SystemDirectory, "shutdown.exe"), args) { UseShellExecute = false, CreateNoWindow = true }))
                p.WaitForExit(10000);
        }

        // Self-check: the wording for every action, the unsaved-title test, the update test
        public static string Check()
        {
            if (Title(Kind.Restart, true) != "Update and restart now?" || Title(Kind.ShutDown, false) != "Shut down now?" || Title(Kind.LogOut, true) != "Log out now?"
                || Verb(Kind.ShutDown, true) != "Update and Shut Down" || Verb(Kind.Restart, false) != "Restart" || Verb(Kind.LogOut, false) != "Log Out")
                return "power sheet: wording";
            if (Countdown(Kind.ShutDown, true, 1) != "Your PC will install updates and shut down in 1 second." || Countdown(Kind.LogOut, false, 30) != "You'll be logged out in 30 seconds.")
                return "power sheet: countdown wording";
            if (!LooksUnsaved("*Untitled - Notepad") || !LooksUnsaved("● notes.md - Visual Studio Code") || LooksUnsaved("Inbox - Outlook") || LooksUnsaved(null))
                return "power sheet: unsaved titles";
            if (!Staged(true, 0, 0) || !Staged(false, 10, 1) || Staged(false, 10, 0) || Staged(false, 0, 1)) return "power sheet: staged update";
            return null;
        }

        // ---- the dim: black, faded by DWM's layered alpha (cheap: Windows blends it, WPF draws it once)

        sealed class Dim : Window
        {
            IntPtr handle;
            const byte Most = 110;
            public Dim()
            {
                WindowStyle = WindowStyle.None; ResizeMode = ResizeMode.NoResize; ShowInTaskbar = false; Topmost = true; ShowActivated = false;
                Background = Brushes.Black;
                Left = SystemParameters.VirtualScreenLeft; Top = SystemParameters.VirtualScreenTop; Width = SystemParameters.VirtualScreenWidth; Height = SystemParameters.VirtualScreenHeight;
                SourceInitialized += (s, e) =>
                {
                    handle = new WindowInteropHelper(this).Handle;
                    Native.SetWindowLong(handle, Native.GWL_EXSTYLE, Native.GetWindowLong(handle, Native.GWL_EXSTYLE) | 0x80000 | Native.WS_EX_TOOLWINDOW); // WS_EX_LAYERED
                    SetLayeredWindowAttributes(handle, 0, 0, 2); // LWA_ALPHA, starts clear
                };
            }
            // to: 0..1 of the full dim, over ms
            public void Fade(double to, int ms, Action done)
            {
                var clock = System.Diagnostics.Stopwatch.StartNew();
                double from = at;
                EventHandler step = null;
                step = (s, e) =>
                {
                    double t = Math.Min(1, clock.ElapsedMilliseconds / (double)ms), ease = 1 - Math.Pow(1 - t, 3);
                    at = from + (to - from) * ease;
                    if (handle != IntPtr.Zero) SetLayeredWindowAttributes(handle, 0, (byte)(Most * at), 2);
                    if (t < 1) return;
                    CompositionTarget.Rendering -= step;
                    if (done != null) done();
                };
                CompositionTarget.Rendering += step;
            }
            double at;
        }

        // ---- the sheet

        sealed class Sheet : GlassWindow
        {
            readonly Kind kind;
            readonly bool update;
            readonly Dim dim = new Dim();
            readonly TextBlock line;
            readonly ScaleTransform bar = new ScaleTransform(1, 1);
            readonly DispatcherTimer second = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            int left = Seconds;
            bool ended;

            public Sheet(Kind kind, bool update, List<AppWindow> unsaved)
            {
                this.kind = kind; this.update = update;
                Topmost = true;
                GlassWidth = 400;
                SizeToContent = SizeToContent.Height;
                Milk = -0.12;
                Soften = 8;
                WindowStartupLocation = WindowStartupLocation.CenterScreen;

                var col = new StackPanel { Margin = new Thickness(22, 20, 22, 18) };
                Color tint = kind == Kind.ShutDown ? IconColors.Red : kind == Kind.Restart ? IconColors.Blue : IconColors.Orange;
                var badge = new Border { Width = 46, Height = 46, CornerRadius = new CornerRadius(23), Background = IconColors.Brush(tint), HorizontalAlignment = HorizontalAlignment.Center,
                    Child = Dropdown.Glyph(kind == Kind.ShutDown ? "" : kind == Kind.Restart ? "" : "", 20, Brushes.White) };
                col.Children.Add(badge);
                var title = Dropdown.Text(Title(kind, update), 16, Theme.Primary, true);
                title.HorizontalAlignment = HorizontalAlignment.Center; title.Margin = new Thickness(0, 12, 0, 4);
                col.Children.Add(title);
                line = Dropdown.Text(Countdown(kind, update, left), 12.5, Theme.Secondary, false);
                line.HorizontalAlignment = HorizontalAlignment.Center;
                col.Children.Add(line);

                // the countdown bar: a scale from full to empty over 30 s (render thread, no layout)
                var track = new Grid { Height = 4, Margin = new Thickness(0, 12, 0, 4) };
                track.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Theme.FillHover });
                track.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = IconColors.Brush(tint), RenderTransform = bar });
                col.Children.Add(track);

                if (unsaved.Count > 0)
                {
                    var head = Dropdown.Text(unsaved.Count == 1 ? "This app may have unsaved work:" : "These apps may have unsaved work:", 12, Theme.Secondary, true);
                    head.Margin = new Thickness(0, 12, 0, 4);
                    col.Children.Add(head);
                    foreach (AppWindow w in unsaved) col.Children.Add(UnsavedRow(w));
                }

                var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 16, 0, 0) };
                buttons.Children.Add(Button("Cancel", null, Cancel));
                if (update) buttons.Children.Add(Button(Verb(kind, false), null, () => Go(false)));
                buttons.Children.Add(Button(Verb(kind, update), IconColors.Brush(tint), () => Go(update)));
                col.Children.Add(buttons);
                Root.Children.Add(col);

                Loaded += (s, e) => { Native.TakeForeground(Handle); Activate(); SpringIn(0.95); };
                PreviewKeyDown += (s, e) =>
                {
                    if (e.Key == Key.Escape) { e.Handled = true; Cancel(); }
                    else if (e.Key == Key.Enter && !e.IsRepeat) { e.Handled = true; Go(update); } // (a held Enter, from Spotlight's "Restart", can't confirm a sheet not yet seen)
                };
                dim.MouseLeftButtonDown += (s, e) => { if (IsVisible) Activate(); else dim.Close(); }; // (a click on the dim keeps the sheet in front)
                second.Tick += (s, e) =>
                {
                    left--;
                    if (left <= 0) { Go(update); return; }
                    line.Text = Countdown(kind, update, left);
                };
                Closed += (s, e) => { second.Stop(); if (open == this) open = null; if (dim.IsVisible) dim.Close(); }; // (Alt+F4: the dim went on eating every click)
            }

            public void Begin()
            {
                dim.Show();
                dim.Fade(1, 220, null);
                Show();
                bar.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(1, 0, TimeSpan.FromSeconds(Seconds)));
                second.Start();
            }

            FrameworkElement UnsavedRow(AppWindow w)
            {
                IntPtr h = w.Handle;
                AppEntry a = Catalog.Find(w.Exe, w.Aumid);
                ImageSource img = a != null && a.Icon != null ? a.Icon : Icons.Get(a != null && a.Aumid != null ? a.Parsing : w.Exe, 32);
                var dp = new DockPanel { Height = 32 };
                var icon = img != null ? (FrameworkElement)new Image { Source = img, Width = 18, Height = 18 } : Dropdown.Glyph("", 14, Theme.Primary);
                icon.Margin = new Thickness(0, 0, 8, 0);
                DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
                dp.Children.Add(icon);
                var show = Button("Show", null, () => { Cancel(); Windows.Activate(h); });
                show.Height = 24; show.Margin = new Thickness(8, 0, 0, 0);
                DockPanel.SetDock(show, System.Windows.Controls.Dock.Right);
                dp.Children.Add(show);
                var name = Dropdown.Text(w.Title, 12.5, Theme.Primary, false);
                name.VerticalAlignment = VerticalAlignment.Center;
                dp.Children.Add(name);
                return dp;
            }

            static Border Button(string text, Brush fill, Action click)
            {
                var label = Dropdown.Text(text, 12.5, fill != null ? Brushes.White : Theme.Primary, true);
                label.VerticalAlignment = VerticalAlignment.Center;
                var b = new Border { Height = 30, CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 0, 14, 1), Margin = new Thickness(8, 0, 0, 0), Cursor = Cursors.Hand,
                    Background = fill ?? Theme.FillHover, Child = label };
                Motion.SpringPress(b);
                b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
                return b;
            }

            void Go(bool withUpdate)
            {
                if (ended) return;
                ended = true;
                second.Stop();
                Run(kind, withUpdate);
                Leave();
            }

            void Cancel()
            {
                if (ended) return;
                ended = true;
                second.Stop();
                Log.Write("power: cancelled");
                Leave();
            }

            void Leave()
            {
                bar.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                dim.Fade(0, 180, () => dim.Close());
                SpringOut(0.95, Close);
            }
        }

        [DllImport("user32.dll")] static extern bool SetLayeredWindowAttributes(IntPtr h, uint key, byte alpha, uint flags);
        [DllImport("user32.dll")] static extern bool ExitWindowsEx(uint flags, uint reason);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] static extern uint InitiateShutdownW(string machine, string message, uint grace, uint flags, uint reason);

        // Turns on a privilege Glass's (admin) token has but keeps off (shutting down needs SeShutdownPrivilege on)
        static void Privilege(string name)
        {
            IntPtr token;
            if (!OpenProcessToken(System.Diagnostics.Process.GetCurrentProcess().Handle, 0x28, out token)) return; // TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY
            try
            {
                var tp = new TOKEN_PRIVILEGES { Count = 1, Attributes = 2 }; // SE_PRIVILEGE_ENABLED
                if (LookupPrivilegeValueW(null, name, out tp.Luid)) AdjustTokenPrivileges(token, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero);
            }
            finally { CloseHandle(token); }
        }
        [StructLayout(LayoutKind.Sequential, Pack = 4)] struct TOKEN_PRIVILEGES { public uint Count; public long Luid; public uint Attributes; }
        [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool LookupPrivilegeValueW(string system, string name, out long luid);
        [DllImport("advapi32.dll", SetLastError = true)] static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAll, ref TOKEN_PRIVILEGES state, uint len, IntPtr prev, IntPtr ret);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    }
}
