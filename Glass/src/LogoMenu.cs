// The menu under the menu bar's logo (like the Apple menu): About, Settings, Task Manager, Force Quit,
// Sleep / Restart / Shut Down, and Glass Settings (its own window). Submenus replace the menu in place.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows.Threading;
using System.Windows;

namespace Glass
{
    public static class LogoMenu
    {
        static void Show(List<GlassMenu.Row> rows) { GlassMenu.Show(rows, new Point(6, MenuBar.BarHeight + 2), false, true); }
        static GlassMenu.Row R(string text, Action run) { return new GlassMenu.Row(text, run); }

        // Submenus (›) open when the mouse rests on them, like macOS
        public static void Open()
        {
            Show(new List<GlassMenu.Row>
            {
                R("About This Laptop", () => Catalog.Open("ms-settings:about")),
                GlassMenu.Row.Line,
                R("System Settings…", () => Catalog.Open("ms-settings:")),
                R("App Store", () => Catalog.Open("ms-windows-store:")),
                R("Check for Updates…", () => Catalog.Open("ms-settings:windowsupdate-action")),
                GlassMenu.Row.Line,
                new GlassMenu.Row("Recent Items", RecentRows()),
                GlassMenu.Row.Line,
                R("Task Manager", () => Run("taskmgr.exe", "", false)),
                R("Force Quit…", ForceQuit),
                GlassMenu.Row.Line,
                new GlassMenu.Row("Sleep, Restart, Shut Down", new List<GlassMenu.Row>
                {
                    R("Sleep", Sleep),
                    GlassMenu.Row.Line,
                    R("Restart…", () => Confirm("Restart now", "/r /t 0")),
                    R("Shut Down…", () => Confirm("Shut down now", "/s /t 0")),
                }),
                R("Lock Screen", () => Native.LockWorkStation()),
                R("Log Out…", () => Confirm("Log out now", "/l")),
                GlassMenu.Row.Line,
                R("Glass Settings…", () => SettingsWindow.Open()), // (SettingsWindow.cs: every Glass setting in one window)
            });
        }

        // The files you opened last (Windows' Recent folder), newest first
        static List<GlassMenu.Row> RecentRows()
        {
            var rows = new List<GlassMenu.Row>();
            try
            {
                string dir = Environment.GetFolderPath(Environment.SpecialFolder.Recent);
                foreach (FileInfo f in new DirectoryInfo(dir).GetFiles("*.lnk").OrderByDescending(f => f.LastWriteTimeUtc).Take(10))
                {
                    string path = f.FullName;
                    rows.Add(R(Path.GetFileNameWithoutExtension(f.Name), () => Catalog.Open(path)));
                }
            }
            catch (Exception e) { Log.Write(e); }
            if (rows.Count == 0) rows.Add(R("No recent items", () => { }));
            return rows;
        }

        // Opened once the menu that was clicked has finished closing (opened during its close, it could go with it)
        public static void Confirm(string text, string args)
        {
            var wait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            wait.Tick += (s, e) =>
            {
                wait.Stop();
                Show(new List<GlassMenu.Row> { R(text, () => Power(args)), R("Cancel", () => { }) });
            };
            wait.Start();
        }

        // shutdown.exe, and its answer in the log when it refuses (nothing showed before)
        static void Power(string args)
        {
            Log.Write("power: shutdown " + args);
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    using (Process p = Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "shutdown.exe"), args)
                        { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true }))
                    {
                        string err = p.StandardError.ReadToEnd();
                        p.WaitForExit(10000);
                        if (p.HasExited && p.ExitCode != 0) Log.Write("power: shutdown said " + p.ExitCode + " " + err.Trim());
                    }
                }
                catch (Exception e) { Log.Write(e); }
            });
        }

        // shortcut: apps can't start Modern Standby directly, so this turns the screen off and Windows goes into
        // standby on its own as with its screen-off timeout; if it ever doesn't, use the power button
        public static void Sleep()
        {
            if (MenuBar.Current != null) Native.PostMessage(MenuBar.Current.Handle, 0x112, new IntPtr(0xF170), new IntPtr(2)); // WM_SYSCOMMAND SC_MONITORPOWER off
        }

        // Every open app (not File Explorer or Glass); picking one asks once, then ends all its processes
        static void ForceQuit()
        {
            var rows = new List<GlassMenu.Row>();
            foreach (var g in Glass.Windows.List().Where(w => w.Exe != null && !w.Exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase))
                .GroupBy(w => w.Exe, StringComparer.OrdinalIgnoreCase).Take(14))
            {
                string exe = g.Key;
                AppEntry a = Catalog.Find(exe, g.First().Aumid);
                string name = a != null ? a.Name : Path.GetFileNameWithoutExtension(exe);
                rows.Add(R(name, () => Show(new List<GlassMenu.Row> { R("Force Quit " + name, () => Kill(exe)), R("Cancel", () => { }) })));
            }
            if (rows.Count == 0) rows.Add(R("No open apps", () => { }));
            Show(rows);
        }

        public static void Kill(string exe)
        {
            foreach (Process p in Process.GetProcesses())
                try { if (string.Equals(Native.ProcessPath(p.Id), exe, StringComparison.OrdinalIgnoreCase)) p.Kill(); }
                catch (Exception e) { Log.Write(e); } // apps running as admin can't be closed from here
                finally { p.Dispose(); }
        }

        // hidden: for shutdown.exe's console; an app started hidden (Task Manager) stays invisible
        static void Run(string file, string args, bool hidden = true)
        {
            try { Process.Start(new ProcessStartInfo(file, args) { UseShellExecute = true, WindowStyle = hidden ? ProcessWindowStyle.Hidden : ProcessWindowStyle.Normal }); }
            catch (Exception e) { Log.Write(e); }
        }
    }
}
