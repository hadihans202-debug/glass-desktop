// The menu under the menu bar's logo (like the Apple menu), v3 (owner approved, round 5; keeps the first v2 layout):
// a laptop card ("Zephyrus G14 · Windows 11 · up 3 h · Glass b30", About ›), Disk / Memory / Battery bars that fill in
// as the menu opens, five coloured quick tiles (Settings, Store, Updates, Tasks, Glass) that lift on hover, Recent as five
// icon tiles with "See all ›" (a page slid in over the menu, typing filters it), rows with coloured icons (Force Quit,
// Lock Screen, Log Out), and three power buttons: Sleep, Restart, Shut Down. With an update staged the last two say
// "Update and restart / shut down" (right-click: without the update). Restart and Shut Down are held 0.6 s (a ring fills)
// and then go through the confirm sheet (PowerSheet). Everything slow is read off the UI thread. Names aren't logged.
using System;
using System.Collections.Generic;
using System.Diagnostics;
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
    public static class LogoMenu
    {
        // Under the logo in the menu bar (DesktopMenu and the --shot run call it too)
        public static void Open() { Dropdown.Toggle("logo", MenuBar.Current != null ? MenuBar.Current.LogoItem : null, Width, Fill); }
        const double Width = 300;

        internal static void Fill(Dropdown d)
        {
            d.Add(Laptop());
            d.Add(Meters());
            d.Add(Tiles());
            var recent = Recent(d);
            if (recent != null) d.Add(recent);
            d.Add(Dropdown.Line());
            d.Add(Item("\uE711", IconColors.Orange, "Force Quit…", "Ctrl+Alt+Esc", () => After(250, Glass.ForceQuit.Open))); // (its panel opens once this menu has closed)
            d.Add(Item("\uE72E", IconColors.Teal, "Lock Screen", "Win+L", () => Native.LockWorkStation()));
            d.Add(Item("\uE748", IconColors.Purple, "Log Out…", null, () => After(250, () => PowerSheet.Show(PowerSheet.Kind.LogOut))));
            d.Add(PowerRow()); // (its own line on top: the hover caption takes the line's place)
        }

        // ---- the card: a laptop in a rounded square, its name, "Windows 11 · up 3 h · Glass b30", About ›

        static string device, windows;

        static FrameworkElement Laptop()
        {
            if (device == null) { device = DeviceName(); windows = WindowsName(false); }
            var square = new Border { Width = 38, Height = 38, CornerRadius = new CornerRadius(10), Background = IconColors.Brush(IconColors.Blue), Margin = new Thickness(0, 0, 10, 0), Child = Dropdown.Glyph("\uE7F8", 18, Brushes.White) };
            var about = Dropdown.Text("About \u203A", 11.5, Theme.Secondary, false);
            about.VerticalAlignment = VerticalAlignment.Center;
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(device, 13.5, Theme.Primary, true));
            text.Children.Add(Dropdown.Text(CardLine(windows, TimeSpan.FromMilliseconds(GetTickCount64()), WhatsNew.Build), 11, Theme.Secondary, false));
            var dp = new DockPanel();
            DockPanel.SetDock(square, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(about, System.Windows.Controls.Dock.Right);
            dp.Children.Add(square);
            dp.Children.Add(about);
            dp.Children.Add(text);
            var card = new Border { CornerRadius = new CornerRadius(12), Background = Theme.Fill, Padding = new Thickness(8), Margin = new Thickness(2, 4, 2, 6), Child = dp, Cursor = Cursors.Hand }; // (4 above: 12 px from the glass, like the bottom)
            Theme.Hover(card, Theme.Fill);
            card.MouseLeftButtonUp += (s, e) =>
            {
                Rect from = Rect.Empty;
                try { Point p = card.PointToScreen(new Point(0, 0)), q = card.PointToScreen(new Point(card.ActualWidth, card.ActualHeight)); from = new Rect(p, q); } catch { }
                Dropdown.CloseAll();
                AboutWindow.Open(from); // (zooms out of this card)
            };
            return card;
        }

        internal static string CardLine(string windows, TimeSpan up, string build)
        {
            var parts = new List<string>();
            if (!string.IsNullOrEmpty(windows)) parts.Add(windows);
            parts.Add("up " + ShortUptime(up));
            parts.Add("Glass " + build);
            return string.Join(" \u00B7 ", parts);
        }
        internal static string ShortUptime(TimeSpan t) { return t.TotalDays >= 1 ? (int)t.TotalDays + " d" : t.TotalHours >= 1 ? (int)t.TotalHours + " h" : Math.Max(1, t.Minutes) + " min"; }

        // "Zephyrus G14" from the BIOS's family ("ROG Zephyrus G14"), else its product name, else "This laptop"
        internal static string DeviceName(string family = null, string product = null, bool read = true)
        {
            if (read)
                try
                {
                    using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"HARDWARE\DESCRIPTION\System\BIOS"))
                        if (k != null) { family = k.GetValue("SystemFamily") as string; product = k.GetValue("SystemProductName") as string; }
                }
                catch (Exception e) { Log.Write(e); }
            string n = !string.IsNullOrWhiteSpace(family) && !family.Contains("To be filled") ? family : product;
            if (string.IsNullOrWhiteSpace(n) || n.Contains("To be filled") || n.Contains("System Product")) return "This laptop";
            n = System.Text.RegularExpressions.Regex.Replace(n.Trim(), @"^(ROG|TUF|ASUS|HP|Dell|Lenovo)\s+", "");
            n = System.Text.RegularExpressions.Regex.Replace(n, @"\s+[A-Z]{2}\d{3}\w*(_\w+)?$", ""); // ("Zephyrus G14 GA403UI_GA403UI": the model code)
            return n;
        }

        // "Windows 11" (or "Windows 11 Pro" with the edition): the registry still says "Windows 10" on 11, the build tells
        internal static string WindowsName(bool edition)
        {
            try
            {
                using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion"))
                {
                    int build; int.TryParse(k.GetValue("CurrentBuild") as string, out build);
                    string ed = k.GetValue("EditionID") as string;
                    return WindowsName(build, edition ? ed : null);
                }
            }
            catch (Exception e) { Log.Write(e); return "Windows"; }
        }
        internal static string WindowsName(int build, string editionId)
        {
            string n = build >= 22000 ? "Windows 11" : build > 0 ? "Windows 10" : "Windows";
            if (string.IsNullOrEmpty(editionId)) return n;
            string ed = editionId.StartsWith("Professional") ? "Pro" : editionId.StartsWith("Core") ? "Home" : editionId.StartsWith("Enterprise") ? "Enterprise" : editionId.StartsWith("Education") ? "Education" : null;
            return ed == null ? n : n + " " + ed;
        }

        // "Ryzen 9", "Core i7", "Core Ultra 7" from the processor's name; else its first two words
        internal static string ShortChip(string name)
        {
            if (string.IsNullOrEmpty(name)) return "";
            name = name.Replace("(R)", "").Replace("(TM)", ""); // ("Intel(R) Core(TM) i7")
            var m = System.Text.RegularExpressions.Regex.Match(name, @"(Ryzen(?: AI)? \d+|Core(?: Ultra)? i?\d+|Snapdragon\S* \S+|Apple M\d)");
            if (m.Success) return m.Groups[1].Value;
            var w = name.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
            return string.Join(" ", w.Take(2));
        }
        internal static string ChipName()
        {
            try { using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"HARDWARE\DESCRIPTION\System\CentralProcessor\0")) return k == null ? "" : ((k.GetValue("ProcessorNameString") as string) ?? "").Trim(); }
            catch (Exception e) { Log.Write(e); return ""; }
        }
        internal static string Uptime(TimeSpan t)
        {
            if (t.TotalDays >= 1) return (int)t.TotalDays + " d " + t.Hours + " h";
            if (t.TotalHours >= 1) return (int)t.TotalHours + " h " + t.Minutes + " m";
            return Math.Max(1, t.Minutes) + " m";
        }

        // ---- Disk (the Windows drive), Memory and Battery: three bars that fill in as the menu opens (a scale: no layout)

        static FrameworkElement Meters()
        {
            var g = new UniformGrid { Columns = 3, Margin = new Thickness(6, 0, 6, 6) };
            double disk = -1, mem = -1, batt = -1;
            string diskSub = "", memSub = "", battSub = "";
            try
            {
                var di = new DriveInfo(System.IO.Path.GetPathRoot(Environment.SystemDirectory));
                if (di.TotalSize > 0) { disk = 1 - di.TotalFreeSpace / (double)di.TotalSize; diskSub = Gb(di.TotalFreeSpace) + " free"; }
            }
            catch (Exception e) { Log.Write(e); }
            var ms = new MEMORYSTATUSEX(); ms.dwLength = (uint)Marshal.SizeOf(typeof(MEMORYSTATUSEX));
            if (GlobalMemoryStatusEx(ref ms)) { mem = ms.dwMemoryLoad / 100.0; memSub = Gb((long)(ms.ullTotalPhys - ms.ullAvailPhys)) + " of " + Gb((long)ms.ullTotalPhys); }
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            if (ps.BatteryChargeStatus != System.Windows.Forms.BatteryChargeStatus.NoSystemBattery && ps.BatteryLifePercent <= 1)
            {
                batt = ps.BatteryLifePercent;
                battSub = BatteryLine(ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online, (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0, ps.BatteryLifeRemaining);
            }
            g.Children.Add(Meter("Disk", disk, diskSub, disk > 0.9 ? IconColors.Red : IconColors.Blue));
            g.Children.Add(Meter("Memory", mem, memSub, mem > 0.85 ? IconColors.Orange : IconColors.Purple));
            g.Children.Add(Meter("Battery", batt, battSub, batt >= 0 && batt <= 0.2 ? IconColors.Red : IconColors.Green));
            return g;
        }

        static string Gb(long bytes) { double gb = bytes / (double)(1L << 30); return (gb >= 100 ? Math.Round(gb).ToString("0") : gb.ToString("0.#")) + " GB"; }

        // "4 h left", "35 min left", "charging", "plugged in"
        internal static string BatteryLine(bool plugged, bool charging, int secondsLeft)
        {
            if (charging) return "charging";
            if (plugged) return "plugged in";
            if (secondsLeft <= 0) return "on battery";
            var t = TimeSpan.FromSeconds(secondsLeft);
            return (t.TotalHours >= 1 ? (int)t.TotalHours + " h" + (t.Minutes >= 10 ? " " + t.Minutes + " m" : "") : Math.Max(1, (int)t.TotalMinutes) + " min") + " left";
        }

        static FrameworkElement Meter(string name, double v, string sub, Color c)
        {
            var head = new DockPanel();
            var pct = Dropdown.Text(v < 0 ? "\u2013" : Math.Round(v * 100) + "%", 10.5, Theme.Primary, true);
            DockPanel.SetDock(pct, System.Windows.Controls.Dock.Right);
            head.Children.Add(pct);
            head.Children.Add(Dropdown.Text(name, 10.5, Theme.Secondary, false));
            var scale = new ScaleTransform(0, 1);
            var fill = new Border { Height = 5, CornerRadius = new CornerRadius(2.5), Background = IconColors.Brush(c), RenderTransform = scale };
            double to = Math.Max(0, Math.Min(1, v));
            if (Motion.On("menus")) scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0, to, TimeSpan.FromMilliseconds(Motion.Ms("menus", 650))) { BeginTime = TimeSpan.FromMilliseconds(60), EasingFunction = Motion.Decelerate });
            else scale.ScaleX = to;
            var track = new Grid { Margin = new Thickness(0, 3, 0, 2) };
            track.Children.Add(new Border { Height = 5, CornerRadius = new CornerRadius(2.5), Background = Theme.FillHover });
            track.Children.Add(fill);
            var stack = new StackPanel { Margin = new Thickness(4, 0, 4, 0) };
            stack.Children.Add(head);
            stack.Children.Add(track);
            stack.Children.Add(Dropdown.Text(sub, 10, Theme.Secondary, false));
            return stack;
        }

        // ---- five coloured quick tiles; each lifts 2 px under the mouse

        static FrameworkElement Tiles()
        {
            var g = new UniformGrid { Columns = 5, Margin = new Thickness(2, 0, 2, 4) };
            g.Children.Add(Tile("\uE713", Color.FromRgb(142, 142, 147), "Settings", () => Catalog.Open("ms-settings:")));
            g.Children.Add(Tile("\uE719", IconColors.Blue, "Store", () => Catalog.Open("ms-windows-store:")));
            g.Children.Add(Tile("\uE895", IconColors.Green, "Updates", () => Catalog.Open("ms-settings:windowsupdate")));
            g.Children.Add(Tile("\uE9D9", IconColors.Orange, "Tasks", () => Run("taskmgr.exe", "", false)));
            g.Children.Add(Tile("\uE790", IconColors.Purple, "Glass", () => SettingsWindow.Open()));
            return g;
        }

        static FrameworkElement Tile(string glyph, Color c, string name, Action run)
        {
            var square = new Border { Width = 38, Height = 38, CornerRadius = new CornerRadius(10), Background = IconColors.Brush(c), Child = Dropdown.Glyph(glyph, 17, Brushes.White), HorizontalAlignment = HorizontalAlignment.Center };
            var label = Dropdown.Text(name, 10.5, Theme.Secondary, false);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            label.Margin = new Thickness(0, 4, 0, 0);
            var lift = new TranslateTransform();
            var stack = new StackPanel { Background = Brushes.Transparent, Cursor = Cursors.Hand, Margin = new Thickness(0, 4, 0, 2), RenderTransform = lift };
            stack.Children.Add(square);
            stack.Children.Add(label);
            var d = TimeSpan.FromMilliseconds(140);
            stack.MouseEnter += (s, e) => lift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-2, d) { EasingFunction = Motion.Standard });
            stack.MouseLeave += (s, e) => lift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, d) { EasingFunction = Motion.Standard });
            Motion.SpringPress(square);
            stack.MouseLeftButtonUp += (s, e) => { e.Handled = true; Dropdown.CloseAll(); Safe(run); };
            return stack;
        }

        // ---- a row with a coloured icon and its shortcut; closes the menu, then runs
        static Border Item(string glyph, Color c, string name, string keys, Action run)
        {
            var row = Dropdown.Row(glyph, name, keys, false, () => { Dropdown.CloseAll(); Safe(run); });
            var dp = row.Child as DockPanel;
            var circle = dp != null ? dp.Children.OfType<Grid>().FirstOrDefault() : null;
            if (circle != null)
            {
                foreach (Ellipse el in circle.Children.OfType<Ellipse>()) el.Fill = IconColors.Brush(c);
                foreach (TextBlock t in circle.Children.OfType<TextBlock>()) t.Foreground = Brushes.White;
            }
            return row;
        }

        // ---- Recent: Windows' Recent folder holds shortcuts to anything opened, also Snipping Tool / Game Bar / Defender links
        // (no file behind them) and old ones whose file is gone; their names carry a counter ("Report (26)"). Kept: shortcuts
        // whose target is a file or folder that exists, each target once, shown by its own name and icon. Read on a pool
        // thread (resolving shortcuts is COM and disk work): at startup (Prefetch) and again each opening; a change rebuilds.
        internal sealed class RecentItem { public string Target, Name; }
        static List<RecentItem> recent; // (null until the first reading is in; up to 20, the tiles show 5)
        static bool recentReading;
        const int RecentKept = 20;

        internal static void Prefetch() { ReadRecent(null); }

        static void ReadRecent(Dropdown d)
        {
            if (recentReading) return;
            recentReading = true;
            int asked = d != null ? d.Opening : 0;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<RecentItem> now = RecentItems();
                PowerSheet.ReadStaged(); // (the power buttons' wording: an update staged or not)
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    recentReading = false;
                    bool same = recent != null && now.Select(i => i.Target).SequenceEqual(recent.Select(i => i.Target), StringComparer.OrdinalIgnoreCase) && staged == PowerSheet.LastStaged;
                    recent = now;
                    staged = PowerSheet.LastStaged;
                    if (!same && d != null && d.Still(asked)) d.Rebuild();
                }));
            });
        }
        static bool staged;

        static List<RecentItem> RecentItems()
        {
            var links = new List<Tuple<string, string>>();
            try
            {
                foreach (FileInfo f in new DirectoryInfo(Environment.GetFolderPath(Environment.SpecialFolder.Recent)).GetFiles("*.lnk").OrderByDescending(f => f.LastWriteTimeUtc).Take(80))
                    links.Add(Tuple.Create(f.Name, LinkTarget(f.FullName)));
            }
            catch (Exception e) { Log.Write(e); }
            // (a mapped drive to an offline NAS stalled each check ~20 s: network drives are skipped before touching the disk)
            var network = new Dictionary<char, bool>();
            Func<string, bool> local = p => { char c = char.ToUpperInvariant(p[0]); bool n; if (!network.TryGetValue(c, out n)) { try { n = new DriveInfo(c + ":\\").DriveType == DriveType.Network; } catch { n = true; } network[c] = n; } return !n; };
            return PickRecent(links, p => local(p) && (File.Exists(p) || Directory.Exists(p)), RecentKept);
        }

        // (shortcut name, its target) newest first → up to n items. Dropped: no target (a URI or a virtual item), a URI
        // target, a missing one, a repeat. shortcut: network paths are dropped too (an offline share can stall the check for
        // ~20 s); allow them with a timeout if the owner wants files from a NAS here.
        internal static List<RecentItem> PickRecent(IEnumerable<Tuple<string, string>> links, Func<string, bool> exists, int n)
        {
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var list = new List<RecentItem>();
            foreach (Tuple<string, string> l in links)
            {
                string t = l.Item2;
                if (string.IsNullOrWhiteSpace(t) || t.Length < 3 || !char.IsLetter(t[0]) || t[1] != ':' || t[2] != '\\') continue; // (local drive paths only)
                if (t.Length > 3) t = t.TrimEnd('\\');
                if (!seen.Add(t) || !exists(t)) continue;
                string name = System.IO.Path.GetFileName(t);
                list.Add(new RecentItem { Target = t, Name = string.IsNullOrEmpty(name) ? t : name });
                if (list.Count == n) break;
            }
            return list;
        }

        // A shortcut's target path, or null (a link to a URI or a virtual item has none)
        static string LinkTarget(string lnk)
        {
            object o = null;
            try
            {
                o = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("00021401-0000-0000-C000-000000000046"))); // ShellLink
                ((System.Runtime.InteropServices.ComTypes.IPersistFile)o).Load(lnk, 0);
                var sb = new System.Text.StringBuilder(1024);
                ((IShellLinkW)o).GetPath(sb, sb.Capacity, IntPtr.Zero, 0);
                return sb.ToString();
            }
            catch { return null; }
            finally { if (o != null) Marshal.ReleaseComObject(o); }
        }

        [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellLinkW
        {
            void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder file, int cch, IntPtr fd, int flags);
        }

        // "Recent" with "See all ›", then five icon tiles
        static FrameworkElement Recent(Dropdown d)
        {
            ReadRecent(d);
            if (recent == null || recent.Count == 0) return null;
            var head = new DockPanel { Margin = new Thickness(10, 6, 8, 2) };
            var all = Dropdown.Text("See all \u203A", 11.5, IconColors.Brush(IconColors.Blue), false);
            all.Cursor = Cursors.Hand;
            all.MouseLeftButtonUp += (s, e) => { e.Handled = true; filter = ""; d.Push("Recent", RecentPage); };
            DockPanel.SetDock(all, System.Windows.Controls.Dock.Right);
            head.Children.Add(all);
            head.Children.Add(Dropdown.Text("Recent", 11.5, Theme.Secondary, true));
            var g = new UniformGrid { Columns = 5, Margin = new Thickness(4, 2, 4, 4) };
            foreach (RecentItem f in recent.Take(5))
            {
                string path = f.Target;
                ImageSource img = Icons.Get(path, 64);
                var tile = new Border { Width = 40, Height = 40, CornerRadius = new CornerRadius(10), Background = Brushes.Transparent, Cursor = Cursors.Hand, ToolTip = f.Name,
                    Child = img != null ? (UIElement)new Image { Source = img, Width = 28, Height = 28 } : Dropdown.Glyph("\uE8A5", 18, Theme.Primary) };
                Theme.Hover(tile, Brushes.Transparent);
                Motion.SpringPress(tile);
                tile.MouseLeftButtonUp += (s, e) => { Dropdown.CloseAll(); Catalog.Open(path); };
                g.Children.Add(tile);
            }
            var stack = new StackPanel();
            stack.Children.Add(head);
            stack.Children.Add(g);
            return stack;
        }

        // The Recent page (slid in): every kept item with its icon and folder; letters filter it, Backspace takes one off
        static string filter = "";
        internal static void RecentFill(Dropdown d) { RecentPage(d); } // (MenuCheck)
        static void RecentPage(Dropdown d)
        {
            d.PageKeys = k =>
            {
                string letter = k >= Key.A && k <= Key.Z ? k.ToString().ToLowerInvariant() : k >= Key.D0 && k <= Key.D9 ? ((char)('0' + (k - Key.D0))).ToString() : k == Key.OemPeriod ? "." : null;
                if (letter != null) { filter += letter; d.RebuildGlide(); return true; }
                if (k == Key.Back) { if (filter.Length > 0) { filter = filter.Substring(0, filter.Length - 1); d.RebuildGlide(); } else d.Pop(); return true; }
                if (k == Key.Left) { d.Pop(); return true; }
                return false;
            };
            d.Add(Dropdown.Info(filter.Length > 0 ? "Filter: \u201C" + filter + "\u201D" : "Type to filter"));
            var shown = Filtered(recent ?? new List<RecentItem>(), filter).Take(filter.Length > 0 ? RecentKept : 12).ToList(); // (12 unfiltered: the page stays about the menu's height; typing searches all 20)
            if (shown.Count == 0) d.Add(Dropdown.Info("No matches"));
            foreach (RecentItem f in shown)
            {
                string path = f.Target;
                Border row = Dropdown.Row(null, f.Name, null, false, () => { Dropdown.CloseAll(); Catalog.Open(path); });
                var dp = (DockPanel)row.Child;
                foreach (TextBlock t in dp.Children.OfType<TextBlock>()) t.TextTrimming = TextTrimming.CharacterEllipsis; // (long file names end in "…"; the full path is the tooltip)
                ImageSource img = Icons.Get(path, 32);
                var icon = img != null ? (FrameworkElement)new Image { Source = img, Width = 20, Height = 20 } : Dropdown.Glyph("\uE8A5", 14, Theme.Primary);
                icon.Margin = new Thickness(0, 0, 10, 0);
                DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
                dp.Children.Insert(0, icon);
                row.ToolTip = path;
                d.Add(row);
            }
        }
        internal static List<RecentItem> Filtered(List<RecentItem> items, string f)
        {
            return f.Length == 0 ? items : items.Where(i => i.Name.IndexOf(f, StringComparison.OrdinalIgnoreCase) >= 0).ToList();
        }

        // ---- Sleep / Restart / Shut Down: three round buttons, the name under them on hover. With an update staged:
        // "Update and restart / shut down" (right-click: without it). Restart and Shut Down are held 0.6 s, then the sheet.

        static FrameworkElement PowerRow()
        {
            var caption = Dropdown.Text("", 11, Theme.Secondary, false);
            var line = Dropdown.Line();
            Action<string> say = t => { caption.Text = t; line.Opacity = string.IsNullOrEmpty(t) ? 1 : 0; }; // (the caption takes the line's place; a property-change hook here was never removed and kept each menu alive)
            caption.HorizontalAlignment = HorizontalAlignment.Center;
            caption.Height = 16; // (kept: the menu doesn't change height as the mouse moves)
            var g = new UniformGrid { Columns = 3, Margin = new Thickness(24, 2, 24, 0) };
            g.Children.Add(Button("\uE708", "Sleep", false, false, say, () => { Dropdown.CloseAll(); After(300, Sleep); }, null));
            g.Children.Add(Button(staged ? "\uE895" : "\uE72C", staged ? "Update and restart" : "Restart", true, false, say,
                () => PowerSheet.Show(PowerSheet.Kind.Restart, true), staged ? (Action)(() => PowerSheet.Show(PowerSheet.Kind.Restart, false)) : null));
            g.Children.Add(Button("\uE7E8", staged ? "Update and shut down" : "Shut Down", true, true, say,
                () => PowerSheet.Show(PowerSheet.Kind.ShutDown, true), staged ? (Action)(() => PowerSheet.Show(PowerSheet.Kind.ShutDown, false)) : null));
            // The separator above the buttons, and the hover caption in its place: the line shows at rest, the caption ("Restart",
            // "Restarting…") replaces it. (Below the buttons its empty line made the bottom padding twice the top, and a shown
            // caption sat 12 px from the edge; above them it left an empty band.)
            line.Margin = new Thickness(10, 0, 10, 0);
            line.VerticalAlignment = VerticalAlignment.Center;
            var band = new Grid { Height = 16, Margin = new Thickness(0, 2, 0, 2) };
            band.Children.Add(line);
            band.Children.Add(caption);
                        var stack = new StackPanel { Margin = new Thickness(0, 0, 0, 4) };
            stack.Children.Add(band);
            stack.Children.Add(g);
            return stack;
        }

        internal const int HoldMs = 600;
        static Action perfRing; // (CcPerf: fills the Restart ring once, doing nothing at the end)

        // plain: a right-click's action (the update skipped), null: right-click does nothing
        static FrameworkElement Button(string glyph, string name, bool hold, bool red, Action<string> say, Action run, Action plain)
        {
            const double D = 40, T = 3;
            var circle = new Ellipse { Fill = red ? IconColors.Brush(IconColors.Red) : Theme.FillHover };
            var icon = Dropdown.Glyph(glyph, 15, red ? Brushes.White : Theme.Primary);
            var grid = new Grid { Width = D, Height = D, Cursor = Cursors.Hand, Background = Brushes.Transparent, HorizontalAlignment = HorizontalAlignment.Center };
            grid.Children.Add(circle);
            grid.Children.Add(icon);
            Motion.SpringPress(grid);
            string label = hold ? name + " \u00B7 hold" : name;
            grid.MouseEnter += (s, e) => say(plain != null ? label + " (right-click: no update)" : label);
            grid.MouseLeave += (s, e) => say("");
            if (!hold)
            {
                grid.MouseLeftButtonUp += (s, e) => { e.Handled = true; Safe(run); };
                return grid;
            }
            // the ring: a dashed circle whose one dash grows round it; its offset is animated, nothing is laid out again
            double len = Math.PI * (D - T) / T; // circumference in dash units (stroke widths)
            var ring = new Ellipse { Stroke = red ? Brushes.White : IconColors.Brush(IconColors.Blue), StrokeThickness = T, StrokeDashArray = new DoubleCollection { len, len }, StrokeDashOffset = len, StrokeDashCap = PenLineCap.Flat,
                RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(-90), IsHitTestVisible = false, Margin = new Thickness(T / 2) };
            grid.Children.Add(ring); // (turned -90°: the dash starts at the top and grows round as the offset falls from len to 0)
            bool armed = false;
            Action<bool, Action> start = (act, what) =>
            {
                armed = true;
                say(name + "…");
                var a = new DoubleAnimation(len, 0, TimeSpan.FromMilliseconds(HoldMs));
                a.Completed += (s, e) => { if (!armed) return; armed = false; ring.BeginAnimation(Shape.StrokeDashOffsetProperty, null); ring.StrokeDashOffset = len; if (act) { Dropdown.CloseAll(); After(250, what); } };
                ring.BeginAnimation(Shape.StrokeDashOffsetProperty, a);
            };
            Action cancel = () =>
            {
                if (!armed) return;
                armed = false;
                say(label);
                ring.BeginAnimation(Shape.StrokeDashOffsetProperty, new DoubleAnimation(len, TimeSpan.FromMilliseconds(160)) { EasingFunction = Motion.Standard }); // (the ring empties again)
            };
            grid.MouseLeftButtonDown += (s, e) => { e.Handled = true; grid.CaptureMouse(); start(true, run); };
            grid.MouseLeftButtonUp += (s, e) => { e.Handled = true; grid.ReleaseMouseCapture(); cancel(); };
            if (plain != null)
            {
                grid.MouseRightButtonDown += (s, e) => { e.Handled = true; grid.CaptureMouse(); start(true, plain); };
                grid.MouseRightButtonUp += (s, e) => { e.Handled = true; grid.ReleaseMouseCapture(); cancel(); };
            }
            grid.LostMouseCapture += (s, e) => cancel();
            if (name.EndsWith("estart") || name == "Update and restart") perfRing = () => start(false, null);
            return grid;
        }

        internal static void PerfRing() { if (perfRing != null) perfRing(); }

        static void Safe(Action a) { try { if (a != null) a(); } catch (Exception e) { Log.Write(e); } }
        static void After(int ms, Action a) { var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) }; t.Tick += (s, e) => { t.Stop(); Safe(a); }; t.Start(); }

        // Self-check: the names, the card and battery wording, the recent filter
        public static string Check()
        {
            if (ShortChip("AMD Ryzen 9 8945HS w/ Radeon 780M Graphics") != "Ryzen 9" || ShortChip("Intel(R) Core(TM) i7-1360P") != "Core i7"
                || ShortChip("Intel(R) Core(TM) Ultra 7 155H") != "Core Ultra 7" || ShortChip("AMD Ryzen AI 9 HX 370 w/ Radeon 890M") != "Ryzen AI 9" || ShortChip(null) != "")
                return "logo menu: chip names";
            if (Uptime(TimeSpan.FromMinutes(192)) != "3 h 12 m" || Uptime(TimeSpan.FromHours(52)) != "2 d 4 h" || Uptime(TimeSpan.FromSeconds(20)) != "1 m")
                return "logo menu: uptime";
            if (DeviceName("ROG Zephyrus G14", "ROG Zephyrus G14 GA403UI_GA403UI", false) != "Zephyrus G14" || DeviceName(null, "ROG Zephyrus G14 GA403UI_GA403UI", false) != "Zephyrus G14"
                || DeviceName("To be filled by O.E.M.", null, false) != "This laptop" || DeviceName("ThinkPad X1 Carbon Gen 11", null, false) != "ThinkPad X1 Carbon Gen 11")
                return "logo menu: device name";
            if (WindowsName(26300, "Professional") != "Windows 11 Pro" || WindowsName(19045, "Core") != "Windows 10 Home" || WindowsName(26100, null) != "Windows 11")
                return "logo menu: Windows name";
            if (CardLine("Windows 11", TimeSpan.FromMinutes(200), "b30") != "Windows 11 \u00B7 up 3 h \u00B7 Glass b30") return "logo menu: card line";
            if (BatteryLine(false, false, 4 * 3600 + 300) != "4 h left" || BatteryLine(false, false, 2100) != "35 min left" || BatteryLine(true, true, -1) != "charging" || BatteryLine(true, false, -1) != "plugged in")
                return "logo menu: battery line";
            if (HoldMs < 400 || HoldMs > 1000) return "logo menu: hold time";
            string other = Glass.ForceQuit.Check() ?? PowerSheet.Check() ?? GlassMenu.Check() ?? AboutWindow.Check();
            if (other != null) return other;
            // Recent: fake shortcuts (no disk reads): the counter suffix, URI links, a missing file, a repeat, a folder, a share
            var have = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { @"C:\Docs\Report.docx", @"C:\Pics", @"\\nas\movie.mkv" };
            var got = PickRecent(new[] {
                Tuple.Create("Report (26).lnk", @"C:\Docs\Report.docx"), Tuple.Create("Snipping (3).lnk", "ms-screenclip:"), Tuple.Create("Game Bar.lnk", ""),
                Tuple.Create("Xbox.lnk", "msxboxl://"), Tuple.Create("Old.lnk", @"C:\Old\gone.txt"), Tuple.Create("Report.lnk", @"c:\docs\report.docx"),
                Tuple.Create("Pics.lnk", @"C:\Pics\"), Tuple.Create("Movie.lnk", @"\\nas\movie.mkv"), Tuple.Create("Defender.lnk", (string)null) }, have.Contains, 5);
            if (string.Join("|", got.Select(i => i.Name + "=" + i.Target)) != @"Report.docx=C:\Docs\Report.docx|Pics=C:\Pics") return "logo menu: recent items filter";
            if (Filtered(got, "rep").Count != 1 || Filtered(got, "").Count != 2 || Filtered(got, "zzz").Count != 0) return "logo menu: recent page filter";
            return null;
        }

        // ---- kept from v1: Actions.cs and the menu bar's app menu use these

        // Opened once the menu that was clicked has finished closing (opened during its close, it could go with it)
        public static void Confirm(string text, string args)
        {
            After(250, () => PowerSheet.Show(args.StartsWith("/r") ? PowerSheet.Kind.Restart : args.StartsWith("/s") ? PowerSheet.Kind.ShutDown : PowerSheet.Kind.LogOut)); // (the round-5 sheet: countdown, unsaved apps, update variants)
        }

        // shortcut: apps can't start Modern Standby directly, so this turns the screen off and Windows goes into
        // standby on its own as with its screen-off timeout; if it ever doesn't, use the power button
        public static void Sleep()
        {
            if (MenuBar.Current != null) Native.PostMessage(MenuBar.Current.Handle, 0x112, new IntPtr(0xF170), new IntPtr(2)); // WM_SYSCOMMAND SC_MONITORPOWER off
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

        [DllImport("kernel32.dll")] static extern ulong GetTickCount64();
        [StructLayout(LayoutKind.Sequential)]
        internal struct MEMORYSTATUSEX { public uint dwLength, dwMemoryLoad; public ulong ullTotalPhys, ullAvailPhys, ullTotalPageFile, ullAvailPageFile, ullTotalVirtual, ullAvailVirtual, ullAvailExtendedVirtual; }
        [DllImport("kernel32.dll")] [return: MarshalAs(UnmanagedType.Bool)] internal static extern bool GlobalMemoryStatusEx(ref MEMORYSTATUSEX m);
    }
}
