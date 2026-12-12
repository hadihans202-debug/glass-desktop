// About This Laptop v3 (owner approved, round 5): Glass's own window in place of ms-settings:about. A big laptop icon, the
// name, "Windows 11 Pro · Glass b30 · up to date"; four spec tiles (Chip, Graphics, Memory in use, Display); the Windows
// drive split into Apps, Games, Documents and System (rough sizes, counted on a low-priority thread at most once a day and
// kept in the settings, never on the UI thread); a battery-health ring (full charge vs design capacity, cycles, the charge
// limit); buttons for Storage, Battery, Drivers and Copy specs. It zooms out of the logo menu's card. Copy specs never
// includes serial numbers, product keys, MAC addresses or the user's name.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class AboutWindow : GlassWindow
    {
        static AboutWindow open;

        // from: the logo menu card's screen rectangle in device pixels (Rect.Empty: grows in place)
        public static void Open(Rect from)
        {
            if (open != null) { open.Activate(); return; }
            try { open = new AboutWindow(from); open.Show(); }
            catch (Exception e) { Log.Write(e); open = null; }
        }

        readonly Rect from;
        readonly StackPanel storageBox = new StackPanel(), batteryBox = new StackPanel();
        bool closed;

        AboutWindow(Rect from)
        {
            this.from = from;
            Title = "About This Laptop";
            GlassWidth = 440;
            SizeToContent = SizeToContent.Height;
            Milk = -0.1;
            Soften = 8;
            MotionArea = "menus";
            WindowStartupLocation = WindowStartupLocation.CenterScreen;

            var col = new StackPanel { Margin = new Thickness(20, 14, 20, 18) };
            col.Children.Add(CloseDot());
            col.Children.Add(Header());
            col.Children.Add(Specs());
            storageBox.Margin = new Thickness(0, 14, 0, 0);
            storageBox.Children.Add(StorageView(null));
            col.Children.Add(storageBox);
            batteryBox.Margin = new Thickness(0, 14, 0, 0);
            col.Children.Add(batteryBox);
            col.Children.Add(Buttons());
            Root.Children.Add(col);
            Root.Background = Brushes.Transparent;
            Root.MouseLeftButtonDown += (s, e) => { if (e.ButtonState == MouseButtonState.Pressed && !(e.OriginalSource is TextBlock)) try { DragMove(); } catch { } };

            Loaded += (s, e) => { Native.TakeForeground(Handle); Activate(); Zoom(); ReadSlow(); };
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { e.Handled = true; Finish(); } };
            Closed += (s, e) => { closed = true; if (open == this) open = null; };
        }

        // Out of the card: the glass grows from a quarter size, centred on the card (transforms only)
        void Zoom()
        {
            if (from.IsEmpty || !Motion.On("menus")) { SpringIn(0.95); return; }
            var src = PresentationSource.FromVisual(this);
            Matrix m = src != null ? src.CompositionTarget.TransformFromDevice : Matrix.Identity;
            Point c = m.Transform(new Point(from.X + from.Width / 2, from.Y + from.Height / 2));
            double w = Math.Max(1, ActualWidth), h = Math.Max(1, ActualHeight);
            Shrink(0.25, new Point((c.X - Left) / w, (c.Y - Top) / h), 0, Motion.Ms("menus", 340));
        }

        void Finish() { if (closed) return; closed = true; SpringOut(0.95, Close); }

        FrameworkElement CloseDot()
        {
            var x = Dropdown.Glyph("", 7, new SolidColorBrush(Color.FromArgb(0, 80, 0, 0)));
            var dot = new Grid { Width = 13, Height = 13, HorizontalAlignment = HorizontalAlignment.Left, Cursor = Cursors.Hand, ToolTip = "Close" };
            dot.Children.Add(new Ellipse { Fill = IconColors.Brush(Color.FromRgb(255, 95, 87)) });
            dot.Children.Add(x);
            dot.MouseEnter += (s, e) => x.Foreground = new SolidColorBrush(Color.FromArgb(200, 80, 0, 0));
            dot.MouseLeave += (s, e) => x.Foreground = new SolidColorBrush(Color.FromArgb(0, 80, 0, 0));
            dot.MouseLeftButtonDown += (s, e) => e.Handled = true;
            dot.MouseLeftButtonUp += (s, e) => { e.Handled = true; Finish(); };
            return dot;
        }

        // ---- the big icon, the name, the version line

        FrameworkElement Header()
        {
            var icon = new Border { Width = 84, Height = 84, CornerRadius = new CornerRadius(22), HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 2, 0, 10),
                Background = new LinearGradientBrush(Color.FromRgb(90, 170, 255), Color.FromRgb(88, 86, 214), 45), Child = Dropdown.Glyph("", 42, Brushes.White) };
            var name = Dropdown.Text(LogoMenu.DeviceName(), 20, Theme.Primary, true);
            name.HorizontalAlignment = HorizontalAlignment.Center;
            var line = Dropdown.Text(VersionLine(LogoMenu.WindowsName(true), WhatsNew.Build, Updater.Waiting), 12, Theme.Secondary, false);
            line.HorizontalAlignment = HorizontalAlignment.Center;
            line.Margin = new Thickness(0, 3, 0, 14);
            var s = new StackPanel();
            s.Children.Add(icon);
            s.Children.Add(name);
            s.Children.Add(line);
            return s;
        }

        // (Updater.Waiting: a newer build is downloaded and waits to be swapped in; Glass knows of no other "latest")
        internal static string VersionLine(string windows, string build, bool newerWaiting)
        {
            return windows + " · Glass " + build + " · " + (newerWaiting ? "update ready" : "up to date");
        }

        // ---- four spec tiles

        FrameworkElement Specs()
        {
            var g = new UniformGrid { Columns = 2, Margin = new Thickness(-4, 0, -4, 0) };
            string chip = LogoMenu.ChipName();
            g.Children.Add(Spec("", IconColors.Blue, "Chip", LogoMenu.ShortChip(chip), ChipDetail(chip, Environment.ProcessorCount), chip));
            var gpus = Gpus();
            var main = gpus.OrderByDescending(x => x.Item2).FirstOrDefault();
            g.Children.Add(Spec("", IconColors.Green, "Graphics", main != null ? ShortGpu(main.Item1) : "–", main != null && main.Item2 > 0 ? Gb(main.Item2, true) + " memory" : "",
                string.Join("\n", gpus.Select(x => x.Item1))));
            var ms = new LogoMenu.MEMORYSTATUSEX(); ms.dwLength = (uint)Marshal.SizeOf(typeof(LogoMenu.MEMORYSTATUSEX));
            long kb; long total = GetPhysicallyInstalledSystemMemory(out kb) ? kb * 1024 : 0;
            if (LogoMenu.GlobalMemoryStatusEx(ref ms))
                g.Children.Add(Spec("", IconColors.Purple, "Memory in use", Gb((long)(ms.ullTotalPhys - ms.ullAvailPhys), false), "of " + Gb(total > 0 ? total : (long)ms.ullTotalPhys, true), null));
            else g.Children.Add(Spec("", IconColors.Purple, "Memory", "–", "", null));
            g.Children.Add(Spec("", IconColors.Orange, "Display", DisplayLine(), "", null));
            return g;
        }

        // "8945HS · 16 threads" (the model after the short name)
        internal static string ChipDetail(string full, int threads)
        {
            string shortName = LogoMenu.ShortChip(full), model = "";
            if (!string.IsNullOrEmpty(full) && shortName.Length > 0)
            {
                string clean = full.Replace("(R)", "").Replace("(TM)", "");
                int at = clean.IndexOf(shortName, StringComparison.Ordinal);
                if (at >= 0)
                {
                    var rest = clean.Substring(at + shortName.Length).Trim().Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
                    if (rest.Length > 0 && rest[0].Any(char.IsDigit)) model = rest[0].TrimStart('-');
                }
            }
            return (model.Length > 0 ? model + " · " : "") + threads + " threads";
        }

        // "RTX 4070 Laptop" from "NVIDIA GeForce RTX 4070 Laptop GPU"; "Radeon 780M" from "AMD Radeon 780M Graphics"
        internal static string ShortGpu(string n)
        {
            if (string.IsNullOrEmpty(n)) return "–";
            n = System.Text.RegularExpressions.Regex.Replace(n.Replace("(R)", "").Replace("(TM)", ""), @"^(NVIDIA\s+GeForce\s+|NVIDIA\s+|GeForce\s+|AMD\s+|Intel\s+)", ""); // (one alternation: an optional group first matched empty and hid the rest)
            n = System.Text.RegularExpressions.Regex.Replace(n, @"\s+(GPU|Graphics)$", "");
            return n.Trim();
        }

        // Display adapters from the registry: (name, dedicated memory bytes); Microsoft's basic adapters left out
        static List<Tuple<string, long>> Gpus()
        {
            var list = new List<Tuple<string, long>>();
            try
            {
                using (var cls = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"))
                    if (cls != null)
                        foreach (string sub in cls.GetSubKeyNames())
                        {
                            if (sub.Length != 4 || !sub.All(char.IsDigit)) continue;
                            try
                            {
                                using (var k = cls.OpenSubKey(sub))
                                {
                                    string desc = k == null ? null : k.GetValue("DriverDesc") as string;
                                    if (string.IsNullOrEmpty(desc) || desc.StartsWith("Microsoft")) continue;
                                    object v = k.GetValue("HardwareInformation.qwMemorySize") ?? k.GetValue("HardwareInformation.MemorySize");
                                    long mem = v is long ? (long)v : v is int ? (uint)(int)v : v is byte[] && ((byte[])v).Length >= 4 ? (((byte[])v).Length >= 8 ? BitConverter.ToInt64((byte[])v, 0) : BitConverter.ToUInt32((byte[])v, 0)) : 0;
                                    if (!list.Any(x => x.Item1 == desc)) list.Add(Tuple.Create(desc, mem));
                                }
                            }
                            catch { } // (a key only the system may read)
                        }
            }
            catch (Exception e) { Log.Write(e); }
            return list;
        }

        // "2880 × 1800 · 120 Hz" (the main display's current mode)
        static string DisplayLine()
        {
            var dm = new DEVMODE { dmSize = (short)Marshal.SizeOf(typeof(DEVMODE)) };
            if (!EnumDisplaySettings(null, -1, ref dm)) return "–"; // ENUM_CURRENT_SETTINGS
            return dm.dmPelsWidth + " × " + dm.dmPelsHeight + (dm.dmDisplayFrequency > 1 ? " · " + dm.dmDisplayFrequency + " Hz" : "");
        }

        static string Gb(long bytes, bool whole)
        {
            double gb = bytes / (double)(1L << 30);
            if (gb >= 1000) return (gb / 1024).ToString("0.#") + " TB";
            return (whole || gb >= 100 ? Math.Round(gb).ToString("0") : gb.ToString("0.0")) + " GB";
        }

        static FrameworkElement Spec(string glyph, Color c, string title, string value, string sub, string tip)
        {
            var circle = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(9), Background = IconColors.Brush(c), Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Top, Child = Dropdown.Glyph(glyph, 14, Brushes.White) };
            var text = new StackPanel();
            text.Children.Add(Dropdown.Text(title, 10.5, Theme.Secondary, false));
            var v = Dropdown.Text(value, 13.5, Theme.Primary, true);
            v.TextTrimming = TextTrimming.CharacterEllipsis;
            text.Children.Add(v);
            if (!string.IsNullOrEmpty(sub)) text.Children.Add(Dropdown.Text(sub, 10.5, Theme.Secondary, false));
            var dp = new DockPanel();
            DockPanel.SetDock(circle, System.Windows.Controls.Dock.Left);
            dp.Children.Add(circle);
            dp.Children.Add(text);
            return new Border { CornerRadius = new CornerRadius(12), Background = Theme.Fill, Padding = new Thickness(10, 9, 10, 9), Margin = new Thickness(4), Child = dp, ToolTip = tip, Height = 66 };
        }

        // ---- storage: the Windows drive, split in four; "Counting…" until the first count is in

        internal sealed class Split { public long Apps, Games, Docs, Used, Total; public DateTime When; }

        FrameworkElement StorageView(Split s)
        {
            long total = 0, free = 0;
            try { var di = new DriveInfo(System.IO.Path.GetPathRoot(Environment.SystemDirectory)); total = di.TotalSize; free = di.TotalFreeSpace; }
            catch (Exception e) { Log.Write(e); }
            var head = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
            var right = Dropdown.Text(total > 0 ? Gb(free, false) + " free of " + Gb(total, true) : "", 11.5, Theme.Secondary, false);
            DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
            head.Children.Add(right);
            head.Children.Add(Dropdown.Text("Storage", 13, Theme.Primary, true));
            var bar = new Grid { Height = 10, ClipToBounds = true };
            bar.Children.Add(new Border { CornerRadius = new CornerRadius(5), Background = Theme.FillHover });
            var parts = new Grid();
            var colours = new[] { IconColors.Blue, IconColors.Purple, IconColors.Orange, Color.FromRgb(142, 142, 147) };
            var names = new[] { "Apps", "Games", "Documents", "System" };
            long used = total - free;
            long[] sizes = s != null ? Parts(s, used) : new[] { 0L, 0L, 0L, Math.Max(0, used) };
            for (int i = 0; i < 4; i++) parts.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, sizes[i]), GridUnitType.Star) });
            parts.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(1, free), GridUnitType.Star) });
            for (int i = 0; i < 4; i++)
            {
                var seg = new Border { Background = IconColors.Brush(s != null ? colours[i] : Color.FromArgb(150, 142, 142, 147)), Margin = new Thickness(0, 0, sizes[i] > 0 ? 1 : 0, 0) };
                Grid.SetColumn(seg, i);
                parts.Children.Add(seg);
            }
            bar.Children.Add(parts);
            bar.Clip = new RectangleGeometry(new Rect(0, 0, 400, 10), 5, 5);
            var scale = new ScaleTransform(0, 1);
            parts.RenderTransform = scale; // (fills in from the left, as the logo menu's bars: a transform, no layout)
            if (Motion.On("menus")) scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(Motion.Ms("menus", 700))) { BeginTime = TimeSpan.FromMilliseconds(120), EasingFunction = Motion.Decelerate });
            else scale.ScaleX = 1;
            var legend = new WrapPanel { Margin = new Thickness(0, 7, 0, 0) };
            if (s == null) legend.Children.Add(Dropdown.Text("Counting what uses the space…", 11, Theme.Secondary, false));
            else
                for (int i = 0; i < 4; i++)
                {
                    var item = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 14, 0) };
                    item.Children.Add(new Ellipse { Width = 8, Height = 8, Fill = IconColors.Brush(colours[i]), Margin = new Thickness(0, 0, 5, 0), VerticalAlignment = VerticalAlignment.Center });
                    item.Children.Add(Dropdown.Text(names[i] + " " + Gb(sizes[i], false), 11, Theme.Secondary, false));
                    legend.Children.Add(item);
                }
            var stack = new StackPanel();
            stack.Children.Add(head);
            stack.Children.Add(bar);
            stack.Children.Add(legend);
            return stack;
        }

        // Apps, Games, Documents, System (what's left of the used space: Windows, page file, apps' data, the rest)
        internal static long[] Parts(Split s, long used)
        {
            long apps = Math.Max(0, s.Apps), games = Math.Max(0, s.Games), docs = Math.Max(0, s.Docs);
            long known = apps + games + docs;
            if (used > 0 && known > used) { double k = used / (double)known; apps = (long)(apps * k); games = (long)(games * k); docs = (long)(docs * k); known = apps + games + docs; } // (the drive changed since the count)
            return new[] { apps, games, docs, Math.Max(0, used - known) };
        }

        // ---- the slow parts, off the UI thread: battery health (WMI) and the storage count (cached a day)

        void ReadSlow()
        {
            Split cached = LoadSplit();
            if (cached != null) Swap(storageBox, StorageView(cached));
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Health h = ReadHealth();
                Dispatcher.BeginInvoke(new Action(() => { if (!closed) Swap(batteryBox, BatteryView(h)); }));
            });
            if ((cached != null && (DateTime.Now - cached.When).TotalHours < 24) || counting) return; // (one count at a time: reopening didn't start a second walk)
            counting = true;
            var t = new Thread(() =>
            {
                Split s = null;
                try { s = Count(); } catch (Exception e) { Log.Write(e); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    counting = false;
                    if (s == null) return;
                    SaveSplit(s);
                    if (open != null) Swap(open.storageBox, open.StorageView(s)); // (the window open now, which may not be the one that asked)
                }));
            }) { IsBackground = true, Priority = ThreadPriority.Lowest };
            t.Start();
        }

        static void Swap(StackPanel box, FrameworkElement now)
        {
            box.Children.Clear();
            box.Children.Add(now);
            if (Motion.On("menus")) now.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(Motion.Ms("menus", 220))) { EasingFunction = Motion.Standard });
        }

        static bool counting;

        static Split LoadSplit()
        {
            var p = Settings.Get("about_storage", "").Split('|');
            long a, g, d, ticks;
            if (p.Length != 4 || !long.TryParse(p[0], out ticks) || !long.TryParse(p[1], out a) || !long.TryParse(p[2], out g) || !long.TryParse(p[3], out d)) return null;
            return new Split { When = new DateTime(ticks), Apps = a, Games = g, Docs = d };
        }
        static void SaveSplit(Split s) { Settings.Set("about_storage", s.When.Ticks + "|" + s.Apps + "|" + s.Games + "|" + s.Docs); }

        // On the Windows drive only: games in the usual library folders; apps in Program Files (both) and the user's
        // Programs folder, games left out; documents in the user's folder, AppData left out. Links and junctions aren't
        // followed. shortcut: fixed folder list, games in other launchers' custom folders count as Apps or System.
        static Split Count()
        {
            string root = System.IO.Path.GetPathRoot(Environment.SystemDirectory);
            string pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), pf86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
            string profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            var games = new[] { System.IO.Path.Combine(pf86, @"Steam\steamapps\common"), System.IO.Path.Combine(pf, @"Steam\steamapps\common"), root + @"SteamLibrary\steamapps\common",
                System.IO.Path.Combine(pf, "Epic Games"), root + "XboxGames", root + "Riot Games", System.IO.Path.Combine(pf, "EA Games"), System.IO.Path.Combine(pf86, "Ubisoft\\Ubisoft Game Launcher\\games") }
                .Where(Directory.Exists).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
            var skipGames = new HashSet<string>(games, StringComparer.OrdinalIgnoreCase);
            var s = new Split { When = DateTime.Now };
            foreach (string g in games) s.Games += Size(g, null);
            foreach (string a in new[] { pf, pf86, System.IO.Path.Combine(local, "Programs") }.Distinct(StringComparer.OrdinalIgnoreCase)) if (Directory.Exists(a)) s.Apps += Size(a, skipGames);
            var skipDocs = new HashSet<string>(skipGames, StringComparer.OrdinalIgnoreCase) { System.IO.Path.Combine(profile, "AppData") };
            if (Directory.Exists(profile)) s.Docs = Size(profile, skipDocs);
            return s;
        }

        static long Size(string dir, HashSet<string> skip)
        {
            long total = 0;
            var stack = new Stack<string>();
            stack.Push(dir);
            while (stack.Count > 0)
            {
                string d = stack.Pop();
                try
                {
                    foreach (FileSystemInfo f in new DirectoryInfo(d).EnumerateFileSystemInfos())
                    {
                        if ((f.Attributes & FileAttributes.ReparsePoint) != 0) continue; // (junctions, OneDrive placeholders: not counted twice, not downloaded)
                        if ((f.Attributes & FileAttributes.Directory) != 0) { if (skip == null || !skip.Contains(f.FullName)) stack.Push(f.FullName); }
                        else total += ((FileInfo)f).Length;
                    }
                }
                catch { } // (a folder this account can't read)
            }
            return total;
        }

        // ---- battery health

        internal sealed class Health { public long Design, Full; public int Cycles, Limit; }

        static Health ReadHealth()
        {
            var h = new Health();
            try
            {
                using (var q = new System.Management.ManagementObjectSearcher(@"root\wmi", "SELECT DesignedCapacity FROM BatteryStaticData"))
                    foreach (System.Management.ManagementObject o in q.Get()) using (o) h.Design += Convert.ToInt64(o["DesignedCapacity"]);
                using (var q = new System.Management.ManagementObjectSearcher(@"root\wmi", "SELECT FullChargedCapacity FROM BatteryFullChargedCapacity"))
                    foreach (System.Management.ManagementObject o in q.Get()) using (o) h.Full += Convert.ToInt64(o["FullChargedCapacity"]);
                using (var q = new System.Management.ManagementObjectSearcher(@"root\wmi", "SELECT CycleCount FROM BatteryCycleCount"))
                    foreach (System.Management.ManagementObject o in q.Get()) using (o) h.Cycles += Convert.ToInt32(o["CycleCount"]);
            }
            catch (Exception e) { Log.Write(e.Message); } // (no battery, or WMI busy)
            try { h.Limit = Charge.Limit(); } catch { h.Limit = -1; }
            return h;
        }

        // 0..1 of the design capacity, capped at 1 (a new battery often reports a little over); -1: unknown
        internal static double HealthOf(long design, long full) { return design <= 0 || full <= 0 ? -1 : Math.Min(1, full / (double)design); }

        internal static string HealthLine(Health h)
        {
            var parts = new List<string>();
            if (h.Full > 0 && h.Design > 0) parts.Add("Full charge " + (h.Full / 1000.0).ToString("0.0") + " of " + (h.Design / 1000.0).ToString("0.0") + " Wh");
            if (h.Cycles > 0) parts.Add(h.Cycles + " cycles");
            if (h.Limit > 0 && h.Limit < 100) parts.Add("Charge limit " + h.Limit + "%");
            return string.Join(" · ", parts);
        }

        static FrameworkElement BatteryView(Health h)
        {
            double v = HealthOf(h.Design, h.Full);
            var head = Dropdown.Text("Battery", 13, Theme.Primary, true);
            head.Margin = new Thickness(0, 0, 0, 6);
            var stack = new StackPanel();
            stack.Children.Add(head);
            if (v < 0) { stack.Children.Add(Dropdown.Text("No battery health reported.", 11.5, Theme.Secondary, false)); return stack; }
            const double D = 64, T = 7;
            double len = Math.PI * (D - T) / T;
            Color c = v >= 0.8 ? IconColors.Green : v >= 0.6 ? IconColors.Orange : IconColors.Red;
            var ring = new Grid { Width = D, Height = D, Margin = new Thickness(0, 0, 14, 0) };
            ring.Children.Add(new Ellipse { Stroke = Theme.FillHover, StrokeThickness = T, Margin = new Thickness(T / 2) });
            var arc = new Ellipse { Stroke = IconColors.Brush(c), StrokeThickness = T, StrokeDashArray = new DoubleCollection { len, len }, StrokeDashOffset = len, StrokeDashCap = PenLineCap.Flat,
                RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(-90), Margin = new Thickness(T / 2) };
            ring.Children.Add(arc);
            var pct = Dropdown.Text(Math.Round(v * 100) + "%", 14, Theme.Primary, true);
            pct.HorizontalAlignment = HorizontalAlignment.Center; pct.VerticalAlignment = VerticalAlignment.Center;
            ring.Children.Add(pct);
            double to = len * (1 - v);
            if (Motion.On("menus")) arc.BeginAnimation(Shape.StrokeDashOffsetProperty, new DoubleAnimation(len, to, TimeSpan.FromMilliseconds(Motion.Ms("menus", 800))) { EasingFunction = Motion.Decelerate });
            else arc.StrokeDashOffset = to;
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(v >= 0.8 ? "Normal" : v >= 0.6 ? "Reduced capacity" : "Service recommended", 13, Theme.Primary, true));
            var line = Dropdown.Text(HealthLine(h), 11.5, Theme.Secondary, false);
            line.TextWrapping = TextWrapping.Wrap;
            text.Children.Add(line);
            var dp = new DockPanel();
            DockPanel.SetDock(ring, System.Windows.Controls.Dock.Left);
            dp.Children.Add(ring);
            dp.Children.Add(text);
            stack.Children.Add(dp);
            return stack;
        }

        // ---- buttons

        FrameworkElement Buttons()
        {
            var g = new UniformGrid { Columns = 4, Margin = new Thickness(-4, 16, -4, 0) };
            g.Children.Add(Button("Storage", () => Catalog.Open("ms-settings:storagesense")));
            g.Children.Add(Button("Battery", () => Catalog.Open("ms-settings:batterysaver")));
            g.Children.Add(Button("Drivers", () => Catalog.Open("ms-settings:windowsupdate-optionalupdates")));
            Border copy = null;
            copy = Button("Copy specs", () =>
            {
                try { Clipboard.SetText(SpecsText()); } catch (Exception e) { Log.Write(e.Message); return; }
                var label = (TextBlock)copy.Child;
                label.Text = "Copied";
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1500) };
                t.Tick += (s, e) => { t.Stop(); label.Text = "Copy specs"; };
                t.Start();
            });
            g.Children.Add(copy);
            return g;
        }

        static Border Button(string text, Action click)
        {
            var label = Dropdown.Text(text, 12, Theme.Primary, true);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            label.VerticalAlignment = VerticalAlignment.Center;
            var b = new Border { Height = 30, CornerRadius = new CornerRadius(15), Margin = new Thickness(4, 0, 4, 0), Cursor = Cursors.Hand, Background = Theme.FillHover, Child = label };
            Theme.Hover(b, Theme.FillHover);
            Motion.SpringPress(b);
            b.MouseLeftButtonDown += (s, e) => e.Handled = true; // (not a window drag)
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { click(); } catch (Exception x) { Log.Write(x); } };
            return b;
        }

        // Chip, graphics, memory, display, Windows: nothing that identifies this one PC or its owner
        internal static string SpecsText()
        {
            long kb; long mem = GetPhysicallyInstalledSystemMemory(out kb) ? kb * 1024 : 0;
            int build = 0;
            try { using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion")) int.TryParse(k.GetValue("CurrentBuild") as string, out build); } catch { }
            var lines = new List<string>
            {
                LogoMenu.DeviceName(),
                LogoMenu.WindowsName(true) + (build > 0 ? " (build " + build + ")" : ""),
                "Chip: " + LogoMenu.ChipName() + " (" + Environment.ProcessorCount + " threads)",
                "Graphics: " + string.Join(", ", Gpus().Select(x => x.Item1 + (x.Item2 >= (1L << 30) ? " (" + Gb(x.Item2, true) + ")" : ""))),
                "Memory: " + (mem > 0 ? Gb(mem, true) : "–"),
                "Display: " + DisplayLine(),
                "Glass " + WhatsNew.Build
            };
            return string.Join(Environment.NewLine, lines);
        }

        // Self-check: the wording and the storage arithmetic (no disk or WMI reads)
        public static string Check()
        {
            if (VersionLine("Windows 11 Pro", "b30", false) != "Windows 11 Pro · Glass b30 · up to date" || !VersionLine("W", "b30", true).EndsWith("update ready")) return "about: version line";
            if (ShortGpu("NVIDIA GeForce RTX 4070 Laptop GPU") != "RTX 4070 Laptop" || ShortGpu("AMD Radeon 780M Graphics") != "Radeon 780M" || ShortGpu("Intel(R) Arc(TM) Graphics") != "Arc") return "about: GPU names";
            if (ChipDetail("AMD Ryzen 9 8945HS w/ Radeon 780M Graphics", 16) != "8945HS · 16 threads" || ChipDetail("Intel(R) Core(TM) i7-1360P", 16) != "16 threads" && ChipDetail("Intel(R) Core(TM) i7-1360P", 16) != "1360P · 16 threads") return "about: chip detail";
            var p = Parts(new Split { Apps = 100, Games = 300, Docs = 50 }, 1000);
            if (p[0] != 100 || p[1] != 300 || p[2] != 50 || p[3] != 550) return "about: storage split";
            p = Parts(new Split { Apps = 400, Games = 400, Docs = 200 }, 500); // (the drive shrank since the count: scaled down, System 0)
            if (p[0] + p[1] + p[2] > 500 || p[3] < 0) return "about: storage split scaled";
            if (HealthOf(76000, 66100) < 0.86 || HealthOf(76000, 66100) > 0.88 || HealthOf(0, 5) != -1 || HealthOf(50000, 52000) != 1) return "about: battery health";
            if (HealthLine(new Health { Design = 76000, Full = 66100, Cycles = 0, Limit = 80 }) != "Full charge 66.1 of 76.0 Wh · Charge limit 80%") return "about: battery line";
            string specs = SpecsText();
            string user = Environment.UserName;
            if (specs.IndexOf("serial", StringComparison.OrdinalIgnoreCase) >= 0 || (user.Length > 2 && specs.IndexOf(user, StringComparison.OrdinalIgnoreCase) >= 0) || System.Text.RegularExpressions.Regex.IsMatch(specs, @"([0-9A-F]{2}[:-]){5}[0-9A-F]{2}", System.Text.RegularExpressions.RegexOptions.IgnoreCase))
                return "about: copy specs leaks an identifier";
            return null;
        }

        [DllImport("kernel32.dll")] [return: MarshalAs(UnmanagedType.Bool)] static extern bool GetPhysicallyInstalledSystemMemory(out long kilobytes);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettings(string device, int mode, ref DEVMODE dm);
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct DEVMODE
        {
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
            public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
            public int dmFields, dmPositionX, dmPositionY, dmDisplayOrientation, dmDisplayFixedOutput;
            public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
            public short dmLogPixels;
            public int dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency, dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight;
        }
    }
}
