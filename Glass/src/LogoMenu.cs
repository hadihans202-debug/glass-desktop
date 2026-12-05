// The menu under the menu bar's logo (like the Apple menu): About, Settings, Task Manager, Force Quit,
// Sleep / Restart / Shut Down, and Glass's own settings. Submenus replace the menu in place.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows;

namespace Glass
{
    public static class LogoMenu
    {
        static void Show(List<GlassMenu.Row> rows) { GlassMenu.Show(rows, new Point(6, MenuBar.BarHeight + 2), false, true); }
        static GlassMenu.Row R(string text, Action run) { return new GlassMenu.Row(text, run); }

        public static void Open()
        {
            Show(new List<GlassMenu.Row>
            {
                R("About This Laptop", () => Catalog.Open("ms-settings:about")),
                GlassMenu.Row.Line,
                R("System Settings…", () => Catalog.Open("ms-settings:")),
                R("Task Manager", () => Run("taskmgr.exe", "")),
                R("Force Quit…", ForceQuit),
                GlassMenu.Row.Line,
                R("Sleep, Restart, Shut Down   ›", Power),
                GlassMenu.Row.Line,
                R("Glass Settings   ›", GlassSettings),
            });
        }

        static void Power()
        {
            Show(new List<GlassMenu.Row>
            {
                R("Sleep", Sleep),
                GlassMenu.Row.Line,
                R("Restart…", () => Confirm("Restart now", "/r /t 0")),
                R("Shut Down…", () => Confirm("Shut down now", "/s /t 0")),
            });
        }

        public static void Confirm(string text, string args)
        {
            Show(new List<GlassMenu.Row> { R(text, () => Run("shutdown.exe", args)), R("Cancel", () => { }) });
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

        static void Kill(string exe)
        {
            foreach (Process p in Process.GetProcesses())
                try { if (string.Equals(Native.ProcessPath(p.Id), exe, StringComparison.OrdinalIgnoreCase)) p.Kill(); }
                catch (Exception e) { Log.Write(e); } // apps running as admin can't be closed from here
                finally { p.Dispose(); }
        }

        static void GlassSettings()
        {
            var rows = new List<GlassMenu.Row>();
            foreach (string[] s in new[] {
                new[] { "Menu bar", "menubar" }, new[] { "Hide Windows taskbar", "hide_taskbar" }, new[] { "Dock", "dock" },
                new[] { "Desktop widgets", "widgets" }, new[] { "Dock magnification", "magnify" },
                new[] { "Minimize into dock", "minimize_fx" }, new[] { "Glass highlights", "highlights" } })
            {
                string key = s[1];
                bool on = Settings.On(key, true);
                rows.Add(R((on ? "✓   " : "      ") + s[0], () => App.Apply(key, !on)));
            }
            rows.Add(GlassMenu.Row.Line);
            rows.Add(R((Appearance.OnBattery ? "      " : "✓   ") + "Auto appearance only when plugged in", () => Appearance.SetOnBattery(!Appearance.OnBattery)));
            bool islands = Settings.On("islands", false);
            rows.Add(R((islands ? "✓   " : "      ") + "Menu bar islands (Glass restarts)", () => { Settings.Set("islands", islands ? "0" : "1"); App.Restart(); }));
            rows.Add(R(Calendar.Urls.Count > 0 ? "Add Google Calendar… (" + Calendar.Urls.Count + " connected)" : "Connect Google Calendar…", Calendar.Ask));
            rows.Add(R("Edit Widgets…", WidgetGallery.Open));
            rows.Add(R("Weather City…", Weather.AskCity));
            rows.Add(R("Quit Glass", App.Quit));
            Show(rows);
        }

        static void Run(string file, string args)
        {
            try { Process.Start(new ProcessStartInfo(file, args) { UseShellExecute = true, WindowStyle = ProcessWindowStyle.Hidden }); }
            catch (Exception e) { Log.Write(e); }
        }
    }
}
