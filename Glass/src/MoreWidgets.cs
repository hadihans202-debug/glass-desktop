// Widget gallery (right-click any widget > Edit Widgets…): every widget with a switch and Small / Medium / Large.
// New widgets: System (CPU/GPU temperature and fans from the ASUS firmware, RAM, power mode), Screen Time (which
// apps were in front today, counted here on this PC only) and World Clock.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public static class WidgetGallery
    {
        public static void Open() { Dropdown.Toggle("widgets", null, 320, Fill); }

        static void Fill(Dropdown d)
        {
            d.Add(Dropdown.Header("Widgets", null));
            foreach (Widgets.Kind k in Widgets.Kinds())
            {
                Widgets.Kind kind = k;
                bool on = Widgets.Enabled(k);
                var row = Dropdown.Row(null, k.Name, null, false, null);
                var dp = (DockPanel)row.Child;
                var right = new StackPanel { Orientation = Orientation.Horizontal };
                int size = Math.Max(0, Math.Min(2, (int)Settings.Num("wsize_" + k.Key, 1)));
                for (int i = 0; i < 3; i++)
                {
                    int s = i;
                    var t = Dropdown.Text("SML"[i].ToString(), 11.5, s == size && on ? Theme.Primary : Theme.Faint, s == size);
                    var b = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(5), Background = s == size && on ? Theme.FillHover : Brushes.Transparent, Child = t, Cursor = System.Windows.Input.Cursors.Hand, ToolTip = new[] { "Small", "Medium", "Large" }[i] };
                    t.HorizontalAlignment = HorizontalAlignment.Center;
                    b.MouseLeftButtonUp += (o, e) =>
                    {
                        Settings.Set("wsize_" + kind.Key, s);
                        WidgetWindow w = App.Widgets != null ? App.Widgets.All.FirstOrDefault(x => x.Key == kind.Key) : null;
                        if (w != null) w.Resize(s);
                        d.Rebuild();
                    };
                    right.Children.Add(b);
                }
                var sw = Dropdown.Switch(on, () => { if (App.Widgets != null) App.Widgets.Set(kind, !on); d.Rebuild(); });
                sw.Margin = new Thickness(10, 0, 0, 0);
                right.Children.Add(sw);
                DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
                dp.Children.Insert(0, right);
                d.Add(row);
            }
            if (App.Widgets == null) d.Add(Dropdown.Info("Desktop widgets are switched off in Glass Settings."));
        }
    }

    // ---------------------------------------------------------------- ASUS firmware sensors (read-only)

    public static class Atk
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr sec, uint mode, uint flags, IntPtr template);
        [DllImport("kernel32.dll")] static extern bool DeviceIoControl(IntPtr h, uint code, byte[] inBuf, int inSize, byte[] outBuf, int outSize, ref uint returned, IntPtr overlapped);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
        const uint Dsts = 0x53545344; // "read a device status", the same call G-Helper and ModePicker use

        static int Get(uint device)
        {
            IntPtr h = CreateFile(@"\\.\ATKACPI", 0xC0000000, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
            if (h == new IntPtr(-1)) return int.MinValue;
            try
            {
                var input = new byte[16];
                BitConverter.GetBytes(Dsts).CopyTo(input, 0);
                BitConverter.GetBytes(8u).CopyTo(input, 4);
                BitConverter.GetBytes(device).CopyTo(input, 8);
                var output = new byte[16];
                uint got = 0;
                return DeviceIoControl(h, 0x0022240C, input, 16, output, 16, ref got, IntPtr.Zero) ? BitConverter.ToInt32(output, 0) : int.MinValue;
            }
            finally { CloseHandle(h); }
        }

        // °C, or -1 (the RTX reads 0 while it's switched off in Eco)
        public static int Temp(bool gpu)
        {
            int r = Get(gpu ? 0x00120097u : 0x00120094u);
            if (r == int.MinValue) return -1;
            r -= 65536;
            return r > 0 && r < 125 ? r : -1;
        }

        // RPM, or -1
        public static int Fan(bool gpu)
        {
            int r = Get(gpu ? 0x00110014u : 0x00110013u);
            if (r == int.MinValue) return -1;
            if (r < 0) r += 65536;
            r &= 0xFFFF;
            return r > 0 && r <= 100 ? r * 100 : r == 0 ? 0 : -1;
        }
    }

    // ---------------------------------------------------------------- System

    public class SystemWidget : WidgetWindow
    {
        public override string Key { get { return "system"; } }
        protected override void OnClick() { Catalog.Open("taskmgr.exe"); }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };

        public SystemWidget()
        {
            tick.Tick += (s, e) => { if (IsVisible) Build(); };
            tick.Start();
            Build();
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("System"));
            int ct = Atk.Temp(false), gt = Atk.Temp(true), cf = Atk.Fan(false), gf = Atk.Fan(true);
            var ci = new Microsoft.VisualBasic.Devices.ComputerInfo();
            double ram = 1 - (double)ci.AvailablePhysicalMemory / ci.TotalPhysicalMemory;
            var grid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 2 };
            grid.Children.Add(Stat("CPU", ct > 0 ? ct + "°" : "—", cf >= 0 ? cf + " rpm" : ""));
            grid.Children.Add(Stat("GPU", gt > 0 ? gt + "°" : "Off", gf >= 0 ? gf + " rpm" : ""));
            grid.Children.Add(Stat("Memory", (int)Math.Round(ram * 100) + "%", (ci.TotalPhysicalMemory / 1073741824.0).ToString("0") + " GB"));
            grid.Children.Add(Stat("Mode", StatusMenus.PowerMode() ?? "—", "G-Helper"));
            Body.Children.Add(grid);
        }

        static FrameworkElement Stat(string label, string value, string sub)
        {
            var col = new StackPanel { Margin = new Thickness(0, 0, 8, 10) };
            col.Children.Add(Text(label, 11.5, Theme.Secondary, FontWeights.SemiBold));
            col.Children.Add(Text(value, 22, Theme.Primary, FontWeights.Light));
            if (sub.Length > 0) col.Children.Add(Text(sub, 11.5, Theme.Secondary, FontWeights.Normal));
            return col;
        }
    }

    // ---------------------------------------------------------------- Screen Time

    // Counts how long each app is in front today (not while locked or idle 5+ minutes). Kept in glass-settings as
    // "date|app*seconds|…", today only.
    public static class ScreenTime
    {
        static string current;
        static DateTime since = DateTime.UtcNow;
        static bool locked;
        static Dictionary<string, double> today;
        static string day;

        public static void Start()
        {
            Load();
            Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) Switch(NameOf(h)); };
            Microsoft.Win32.SystemEvents.SessionSwitch += (s, e) =>
            {
                if (e.Reason == Microsoft.Win32.SessionSwitchReason.SessionLock) { Count(); locked = true; Save(); }
                else if (e.Reason == Microsoft.Win32.SessionSwitchReason.SessionUnlock) { locked = false; since = DateTime.UtcNow; }
            };
            // Counted every minute, saved every 10 (each save rewrites the settings file and waits for the disk, on the UI thread)
            var t = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
            int minutes = 0;
            t.Tick += (s, e) => { Count(); if (++minutes % 10 == 0) Save(); };
            t.Start();
            Microsoft.Win32.SystemEvents.SessionEnding += (s, e) => Flush();
            Switch(NameOf(Native.GetForegroundWindow()));
        }

        // Adds the time since the last check to the app in front (idle time beyond 5 minutes isn't counted)
        static void Count()
        {
            DateTime now = DateTime.UtcNow;
            double secs = (now - since).TotalSeconds, idle = Native.IdleSeconds();
            since = now;
            if (locked || current == null || !Settings.On("screen_time", true)) return; // (switched off in Settings: not counted)
            if (idle > 300) secs = Math.Max(0, secs - (idle - 300));
            if (day != DateTime.Today.ToString("yyyy-MM-dd")) { today = new Dictionary<string, double>(); day = DateTime.Today.ToString("yyyy-MM-dd"); }
            double had;
            today.TryGetValue(current, out had);
            today[current] = had + secs;
        }

        static void Switch(string app) { Count(); if (app != null) current = app; }

        public static List<KeyValuePair<string, double>> Top(int n)
        {
            if (today == null) Load(); // (not started yet)
            Count();
            return today.Where(k => k.Value >= 60).OrderByDescending(k => k.Value).Take(n).ToList();
        }

        public static double Total { get { return today == null ? 0 : today.Values.Sum(); } }

        static string NameOf(IntPtr h)
        {
            int pid;
            Native.GetWindowThreadProcessId(h, out pid);
            if (pid == Native.Pid) return null; // Glass itself: keep counting the app under it
            string cls = Native.ClassOf(h), exe = Native.ProcessPath(pid);
            if (cls == "Progman" || cls == "WorkerW" || cls == "LockScreenInputOcclusionFrame") return "Desktop";
            AppEntry a = Catalog.Find(exe, Native.WindowAumid(h) ?? Native.ProcessAumid(pid));
            if (a != null) return a.Name;
            try { string d = System.Diagnostics.FileVersionInfo.GetVersionInfo(exe).FileDescription; if (!string.IsNullOrWhiteSpace(d)) return d.Trim(); } catch { }
            return exe != null ? System.IO.Path.GetFileNameWithoutExtension(exe) : null;
        }

        static void Load()
        {
            today = new Dictionary<string, double>();
            day = DateTime.Today.ToString("yyyy-MM-dd");
            string[] parts = Settings.Get("screentime", "").Split('|');
            if (parts.Length == 0 || parts[0] != day) return;
            foreach (string p in parts.Skip(1))
            {
                int i = p.LastIndexOf('*'); double v;
                if (i > 0 && double.TryParse(p.Substring(i + 1), NumberStyles.Float, CultureInfo.InvariantCulture, out v)) today[p.Substring(0, i)] = v;
            }
        }

        // Quit, sign out: the minutes since the last save
        public static void Flush() { if (today == null) return; Count(); Save(); }

        static void Save()
        {
            Settings.Set("screentime", day + "|" + string.Join("|", today.OrderByDescending(k => k.Value).Take(30)
                .Select(k => k.Key.Replace("|", "").Replace("*", "") + "*" + ((int)k.Value).ToString(CultureInfo.InvariantCulture))));
        }

        public static string Span(double secs) { var t = TimeSpan.FromSeconds(secs); return t.TotalHours >= 1 ? (int)t.TotalHours + " h " + t.Minutes + " min" : Math.Max(1, t.Minutes) + " min"; }
    }

    public class ScreenTimeWidget : WidgetWindow
    {
        public override string Key { get { return "screentime"; } }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
        static readonly Brush Bar = Freeze(new SolidColorBrush(Color.FromRgb(10, 132, 255)));
        static Brush Freeze(Brush b) { b.Freeze(); return b; }

        public ScreenTimeWidget()
        {
            tick.Tick += (s, e) => { if (IsVisible) Build(); };
            tick.Start();
            Build();
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("Screen Time"));
            List<KeyValuePair<string, double>> top = ScreenTime.Top(5);
            var total = Text(ScreenTime.Span(ScreenTime.Total), 24, Theme.Primary, FontWeights.Light);
            total.Margin = new Thickness(0, -4, 0, 8);
            Body.Children.Add(total);
            double most = top.Count > 0 ? top[0].Value : 1;
            foreach (var k in top)
            {
                var row = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                var t = Text(ScreenTime.Span(k.Value), 11.5, Theme.Secondary, FontWeights.Normal);
                DockPanel.SetDock(t, System.Windows.Controls.Dock.Right);
                row.Children.Add(t);
                var col = new StackPanel();
                col.Children.Add(Text(k.Key, 12.5, Theme.Primary, FontWeights.Normal));
                col.Children.Add(new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Bar, HorizontalAlignment = HorizontalAlignment.Left, Width = Math.Max(4, (Width - 2 * Shadow - 120) * k.Value / most), Margin = new Thickness(0, 3, 0, 0) });
                row.Children.Add(col);
                Body.Children.Add(row);
            }
            if (top.Count == 0) Body.Children.Add(Text("Counting from now", 12.5, Theme.Secondary, FontWeights.Normal));
        }
    }

    // ---------------------------------------------------------------- World Clock

    public class WorldClockWidget : WidgetWindow
    {
        public override string Key { get { return "worldclock"; } }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
        // Cities you can add (Windows time zone ids)
        static readonly string[,] Cities =
        {
            { "Dubai", "Arabian Standard Time" }, { "London", "GMT Standard Time" }, { "New York", "Eastern Standard Time" },
            { "Los Angeles", "Pacific Standard Time" }, { "Chicago", "Central Standard Time" }, { "Toronto", "Eastern Standard Time" },
            { "Riyadh", "Arab Standard Time" }, { "Istanbul", "Turkey Standard Time" }, { "Paris", "Romance Standard Time" },
            { "Berlin", "W. Europe Standard Time" }, { "Delhi", "India Standard Time" }, { "Singapore", "Singapore Standard Time" },
            { "Tokyo", "Tokyo Standard Time" }, { "Sydney", "AUS Eastern Standard Time" }, { "Beijing", "China Standard Time" }, { "Karachi", "Pakistan Standard Time" },
        };

        public WorldClockWidget()
        {
            tick.Tick += (s, e) => Build();
            tick.Start();
            Build();
        }

        static List<string> Chosen() { return Settings.Get("world_cities", "Dubai").Split('|').Where(c => c.Length > 0).ToList(); }

        static string Zone(string city)
        {
            for (int i = 0; i < Cities.GetLength(0); i++) if (Cities[i, 0] == city) return Cities[i, 1];
            return null;
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("World Clock"));
            foreach (string city in Chosen())
            {
                TimeZoneInfo z;
                try { z = TimeZoneInfo.FindSystemTimeZoneById(Zone(city)); } catch { continue; }
                DateTime there = TimeZoneInfo.ConvertTime(DateTime.Now, z);
                double diff = Math.Round((there - DateTime.Now).TotalHours * 2) / 2;
                string day = there.Date == DateTime.Today ? "Today" : there.Date > DateTime.Today ? "Tomorrow" : "Yesterday";
                var row = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                var time = Text(there.ToString("t", CultureInfo.CurrentCulture), 22, Theme.Primary, FontWeights.Light);
                DockPanel.SetDock(time, System.Windows.Controls.Dock.Right);
                row.Children.Add(time);
                var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                col.Children.Add(Text(city, 13.5, Theme.Primary, FontWeights.SemiBold));
                col.Children.Add(Text(day + ", " + (diff >= 0 ? "+" : "") + diff + " h", 11.5, Theme.Secondary, FontWeights.Normal));
                row.Children.Add(col);
                Body.Children.Add(row);
            }
        }

        protected override List<GlassMenu.Row> MenuRows()
        {
            var rows = new List<GlassMenu.Row>();
            List<string> chosen = Chosen();
            rows.Add(new GlassMenu.Row("Add City…", () =>
            {
                var add = new List<GlassMenu.Row>();
                for (int i = 0; i < Cities.GetLength(0); i++)
                {
                    string c = Cities[i, 0];
                    if (!chosen.Contains(c)) add.Add(new GlassMenu.Row(c, () => { Settings.Set("world_cities", string.Join("|", chosen.Concat(new[] { c }))); Build(); }));
                }
                POINT p; Native.GetCursorPos(out p);
                GlassMenu.Show(add, new Point(p.X / Dpi, p.Y / Dpi), false, true);
            }));
            foreach (string c in chosen)
            {
                string city = c;
                rows.Add(new GlassMenu.Row("Remove " + city, () => { Settings.Set("world_cities", string.Join("|", chosen.Where(x => x != city))); Build(); }));
            }
            return rows;
        }
    }
}
