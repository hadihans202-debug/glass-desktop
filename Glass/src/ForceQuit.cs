// Force Quit v2 (owner approved, round 5): one glass panel listing the open apps with their icon, CPU and memory (the
// whole process tree each). Apps that stopped answering go on top in red, "frozen 12 s" (IsHungAppWindow, timed from
// when Glass first saw it). Click rows to select several; sort by the CPU or Memory column. Restart App ends the tree
// and starts the same app again as the signed-in user; Force Quit ends the tree (asks once more on the button). File
// Explorer and Glass are never listed or ended. Ctrl+Alt+Esc opens it. Process data is read on a pool thread every
// 1.5 s; rows are fixed-height and update their text in place. Names and titles aren't logged.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public class ForceQuit : GlassWindow
    {
        // ---- the data: one item per app (by its exe), read off the UI thread

        internal sealed class Item
        {
            public string Exe, Aumid;
            public List<int> Tree = new List<int>();
            public double Cpu;      // percent of the whole CPU, over the last reading
            public long Mem;        // private bytes, whole tree
            public double FrozenFor; // seconds; 0: answering
        }

        static readonly Dictionary<string, DateTime> hungSince = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase);
        static Dictionary<int, long> lastCpu = new Dictionary<int, long>(); static DateTime lastAt;
        static readonly string[] never = { "explorer.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "smss.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "sihost.exe", "ctfmon.exe" };

        static List<Item> Read()
        {
            var procs = Snapshot(); // pid → (parent, exe file name)
            var kids = new Dictionary<int, List<int>>();
            foreach (var p in procs) { List<int> l; if (!kids.TryGetValue(p.Value.Item1, out l)) kids[p.Value.Item1] = l = new List<int>(); l.Add(p.Key); }
            var items = new Dictionary<string, Item>(StringComparer.OrdinalIgnoreCase);
            var hungNow = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var windowed = new Dictionary<int, string>(); // pid → exe of every process that has a window of its own
            int mySession = SessionOf(Native.Pid);
            foreach (AppWindow w in Windows.List())
            {
                if (w.Pid != 0 && w.Exe != null) windowed[w.Pid] = w.Exe;
                if (w.Exe == null || w.Pid == 0 || IsNever(System.IO.Path.GetFileName(w.Exe))) continue;
                Item it;
                if (!items.TryGetValue(w.Exe, out it)) items[w.Exe] = it = new Item { Exe = w.Exe, Aumid = w.Aumid };
                if (!it.Tree.Contains(w.Pid)) it.Tree.Add(w.Pid);
                if (IsHungAppWindow(w.Handle)) hungNow.Add(w.Exe);
            }
            // the same exe's other processes (Chrome's renderers are children; some apps run side processes), then all children
            string self = System.IO.Path.GetFileName(Native.ProcessPath(Native.Pid) ?? "");
            foreach (Item it in items.Values)
            {
                string file = System.IO.Path.GetFileName(it.Exe);
                foreach (var p in procs) if (string.Equals(p.Value.Item2, file, StringComparison.OrdinalIgnoreCase) && !it.Tree.Contains(p.Key) && SessionOf(p.Key) == mySession && string.Equals(Native.ProcessPath(p.Key), it.Exe, StringComparison.OrdinalIgnoreCase)) it.Tree.Add(p.Key);
                var seen = new HashSet<int>(it.Tree);
                var born = new Dictionary<int, long>();
                for (int i = 0; i < it.Tree.Count; i++)
                {
                    List<int> l;
                    if (!kids.TryGetValue(it.Tree[i], out l)) continue;
                    foreach (int k in l)
                        if (k != Native.Pid && !seen.Contains(k) && !IsNever(procs[k].Item2) && !string.Equals(procs[k].Item2, self, StringComparison.OrdinalIgnoreCase)
                            && !OwnApp(windowed, k, it.Exe) // (an app started FROM this one, a launcher's Word say, is its own app: it and its children stay)
                            && Born(k, born) >= Born(it.Tree[i], born)) { seen.Add(k); it.Tree.Add(k); } // (started after its parent: a reused parent id isn't a child)
                }
            }
            // CPU (time used since the last reading) and memory
            DateTime now = DateTime.UtcNow;
            double wall = lastAt == default(DateTime) ? 0 : (now - lastAt).TotalMilliseconds * 10000 * Environment.ProcessorCount; // in 100 ns ticks
            var cpuNow = new Dictionary<int, long>();
            foreach (Item it in items.Values)
            {
                long used = 0;
                foreach (int pid in it.Tree)
                {
                    long cpu, mem;
                    if (!Usage(pid, out cpu, out mem)) continue;
                    cpuNow[pid] = cpu;
                    it.Mem += mem;
                    long was;
                    if (lastCpu.TryGetValue(pid, out was) && cpu >= was) used += cpu - was;
                }
                it.Cpu = wall > 0 ? Math.Min(100, used * 100.0 / wall) : 0;
            }
            lastCpu = cpuNow; lastAt = now;
            lock (hungSince)
            {
                foreach (string k in hungSince.Keys.Where(k => !hungNow.Contains(k)).ToList()) hungSince.Remove(k);
                foreach (string k in hungNow) if (!hungSince.ContainsKey(k)) hungSince[k] = now;
                foreach (Item it in items.Values) { DateTime t; if (hungSince.TryGetValue(it.Exe, out t)) it.FrozenFor = Math.Max(0.1, (now - t).TotalSeconds); }
            }
            return items.Values.ToList();
        }

        // A child with a window of its own that isn't the same program
        static bool OwnApp(Dictionary<int, string> windowed, int pid, string exe) { string e; return windowed.TryGetValue(pid, out e) && !string.Equals(e, exe, StringComparison.OrdinalIgnoreCase); }

        // The session a process runs in (-1: unreadable); the same-exe pass keeps to the user's own (not a service's copy)
        static int SessionOf(int pid) { uint s; return ProcessIdToSessionId((uint)pid, out s) ? (int)s : -1; }
        [DllImport("kernel32.dll")] static extern bool ProcessIdToSessionId(uint pid, out uint session);

        // Programs that run the real app from their arguments (Core's Windows.Hosts): restarting them starts a bare interpreter,
        // so Restart App is greyed out for them
        internal static bool IsHost(string exe) { return exe != null && Array.IndexOf(Windows.Hosts, System.IO.Path.GetFileNameWithoutExtension(exe).ToLowerInvariant()) >= 0; }

        static long Born(int pid, Dictionary<int, long> cache)
        {
            long t;
            if (cache.TryGetValue(pid, out t)) return t;
            t = long.MaxValue; // (unreadable: never counted as a child)
            IntPtr h = OpenProcess(0x1000, false, pid);
            if (h != IntPtr.Zero) try { long x, k, u; if (!GetProcessTimes(h, out t, out x, out k, out u)) t = long.MaxValue; } finally { CloseHandle(h); }
            return cache[pid] = t;
        }

        static bool IsNever(string file) { return never.Any(n => string.Equals(n, file, StringComparison.OrdinalIgnoreCase)); }

        // Frozen first (longest first), then by CPU or memory
        internal static List<Item> Sorted(IEnumerable<Item> items, bool byCpu)
        {
            return items.OrderByDescending(i => i.FrozenFor > 0).ThenByDescending(i => i.FrozenFor)
                .ThenByDescending(i => byCpu ? i.Cpu : i.Mem).ThenByDescending(i => byCpu ? i.Mem : (long)(i.Cpu * 1000)).ToList();
        }

        internal static string Bytes(long b) { return b >= 1L << 30 ? (b / (double)(1L << 30)).ToString("0.0") + " GB" : Math.Max(1, b >> 20) + " MB"; }
        internal static string Frozen(double s) { return s < 60 ? "frozen " + Math.Max(1, (int)s) + " s" : "frozen " + (int)(s / 60) + " min"; }

        // ---- ending and restarting (pool thread)

        static void End(Item it)
        {
            foreach (int pid in Enumerable.Reverse(it.Tree)) // (children first: a parent ended first can restart them)
            {
                if (pid == Native.Pid) continue;
                try { using (Process p = Process.GetProcessById(pid)) if (!IsNever(System.IO.Path.GetFileName(Native.ProcessPath(pid) ?? ""))) p.Kill(); }
                catch { } // (gone already, or protected)
            }
        }

        static void Restart(Item it)
        {
            End(it);
            for (int i = 0; i < 30 && it.Tree.Any(Alive); i++) Thread.Sleep(100); // (single-instance apps would hand the start to the old copy)
            bool store = it.Aumid != null && it.Exe.IndexOf("\\WindowsApps\\", StringComparison.OrdinalIgnoreCase) >= 0;
            string file = store ? System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe") : it.Exe, args = store ? "shell:AppsFolder\\" + it.Aumid : "";
            App.Wpf.Dispatcher.BeginInvoke(new Action(() => { if (!Native.RunAsUser(file, args)) Log.Write("force quit: restart didn't start the app"); })); // (the shell's COM objects want the UI thread)
        }

        static bool Alive(int pid)
        {
            IntPtr h = OpenProcess(0x00100000, false, pid); // SYNCHRONIZE
            if (h == IntPtr.Zero) return false;
            try { return WaitForSingleObject(h, 0) != 0; } finally { CloseHandle(h); }
        }

        // ---- the panel

        static ForceQuit open;

        public static void Open()
        {
            if (open != null) { open.Activate(); return; }
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<Item> first;
                try { Read(); Thread.Sleep(250); first = Read(); } // (two readings: the CPU column needs a span of time)
                catch (Exception e) { Log.Write(e); return; }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { if (open == null) { open = new ForceQuit(first); open.Show(); } }));
            });
        }

        const double RowH = 40;
        readonly StackPanel list = new StackPanel();
        readonly Dictionary<string, Row> rows = new Dictionary<string, Row>(StringComparer.OrdinalIgnoreCase);
        readonly HashSet<string> picked = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        readonly TextBlock count = Dropdown.Text("", 12, Theme.Secondary, false), cpuHead, memHead;
        readonly Border restartButton, quitButton;
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1500) };
        List<Item> items;
        bool byCpu, reading, closed, confirming;
        int cursor = -1;

        sealed class Row { public Border Box; public TextBlock Name, Sub, Cpu, Mem; public Border Dot; public Item Item; }

        ForceQuit(List<Item> first)
        {
            Topmost = true;
            GlassWidth = 460;
            SizeToContent = SizeToContent.Height;
            Milk = -0.12;
            Soften = 8;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            items = first;

            var col = new StackPanel { Margin = new Thickness(16, 14, 16, 14) };
            var title = Dropdown.Text("Force Quit", 15, Theme.Primary, true);
            col.Children.Add(title);
            col.Children.Add(new TextBlock { Text = "Pick one or more apps. Frozen apps are listed first.", FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 2, 0, 10) });

            // column heads: CPU and Memory sort the list
            var head = new Grid { Margin = new Thickness(8, 0, 8, 4) };
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(64) });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(76) });
            head.Children.Add(Dropdown.Text("App", 11, Theme.Secondary, false));
            cpuHead = SortHead("CPU", 1, true);
            memHead = SortHead("Memory", 2, false);
            head.Children.Add(cpuHead);
            head.Children.Add(memHead);
            col.Children.Add(head);

            int shown = Math.Max(4, Math.Min(8, first.Count)); // (the list keeps this height: apps coming and going scroll, the panel doesn't jump)
            col.Children.Add(new ScrollViewer { Content = list, Height = shown * RowH, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, PanningMode = PanningMode.VerticalOnly, Focusable = false });

            var bottom = new DockPanel { Margin = new Thickness(0, 12, 0, 0), LastChildFill = false };
            count.VerticalAlignment = VerticalAlignment.Center;
            bottom.Children.Add(count);
            quitButton = Button("Force Quit", true, () => Ask(false));
            restartButton = Button("Restart App", false, () => Ask(true));
            DockPanel.SetDock(quitButton, System.Windows.Controls.Dock.Right);
            DockPanel.SetDock(restartButton, System.Windows.Controls.Dock.Right);
            bottom.Children.Add(quitButton);
            bottom.Children.Add(restartButton);
            col.Children.Add(bottom);
            Root.Children.Add(col);

            Fill();
            Loaded += (s, e) => { Native.TakeForeground(Handle); Activate(); SpringIn(0.95); };
            Deactivated += (s, e) => Finish();
            Closed += (s, e) => { closed = true; tick.Stop(); if (open == this) open = null; };
            PreviewKeyDown += Keys;
            tick.Tick += (s, e) => Again();
            tick.Start();
        }

        TextBlock SortHead(string text, int column, bool cpu)
        {
            var t = Dropdown.Text(text, 11, Theme.Secondary, false);
            t.HorizontalAlignment = HorizontalAlignment.Right;
            t.Cursor = Cursors.Hand;
            Grid.SetColumn(t, column);
            t.MouseLeftButtonUp += (s, e) => { byCpu = cpu; Fill(); };
            return t;
        }

        Border Button(string text, bool red, Action click)
        {
            var label = Dropdown.Text(text, 12.5, red ? Brushes.White : Theme.Primary, true);
            label.VerticalAlignment = VerticalAlignment.Center;
            var b = new Border { Height = 30, CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 0, 14, 1), Margin = new Thickness(8, 0, 0, 0), Cursor = Cursors.Hand,
                Background = red ? (Brush)IconColors.Brush(IconColors.Red) : Theme.FillHover, Child = label };
            Motion.SpringPress(b);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; if (picked.Count > 0) click(); };
            return b;
        }

        // Lays out the rows in order: a row is made once per app and moved, its text set in place
        void Fill()
        {
            var order = Sorted(items, byCpu);
            cpuHead.FontWeight = byCpu ? FontWeights.SemiBold : FontWeights.Normal;
            memHead.FontWeight = byCpu ? FontWeights.Normal : FontWeights.SemiBold;
            foreach (string gone in rows.Keys.Where(k => !order.Any(i => string.Equals(i.Exe, k, StringComparison.OrdinalIgnoreCase))).ToList()) { list.Children.Remove(rows[gone].Box); rows.Remove(gone); picked.Remove(gone); }
            for (int i = 0; i < order.Count; i++)
            {
                Row r;
                if (!rows.TryGetValue(order[i].Exe, out r)) rows[order[i].Exe] = r = MakeRow(order[i]);
                r.Item = order[i];
                Paint(r);
                int at = list.Children.IndexOf(r.Box);
                if (at != i) { if (at >= 0) list.Children.RemoveAt(at); list.Children.Insert(Math.Min(i, list.Children.Count), r.Box); }
            }
            if (order.Count == 0 && list.Children.Count == 0) list.Children.Add(new Border { Height = RowH, Child = Dropdown.Info("No open apps") });
            else if (order.Count > 0) foreach (UIElement c in list.Children.OfType<Border>().Where(b => !rows.Values.Any(r => r.Box == b)).ToList()) list.Children.Remove(c);
            Buttons();
        }

        Row MakeRow(Item it)
        {
            var r = new Row { Item = it };
            AppEntry a = Catalog.Find(it.Exe, it.Aumid);
            string name = a != null && !string.IsNullOrEmpty(a.Name) ? a.Name : System.IO.Path.GetFileNameWithoutExtension(it.Exe);
            ImageSource img = a != null && a.Icon != null ? a.Icon : Icons.Get(a != null && a.Aumid != null ? a.Parsing : it.Exe, 64);
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(22) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(32) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(64) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(76) });
            r.Dot = new Border { Width = 14, Height = 14, CornerRadius = new CornerRadius(7), BorderThickness = new Thickness(1.5), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left };
            g.Children.Add(r.Dot);
            var icon = img != null ? (UIElement)new Image { Source = img, Width = 24, Height = 24 } : Dropdown.Glyph("", 16, Theme.Primary);
            Grid.SetColumn(icon, 1);
            g.Children.Add(icon);
            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            r.Name = Dropdown.Text(name, 13, Theme.Primary, false);
            r.Sub = Dropdown.Text("", 11, IconColors.Brush(IconColors.Red), false);
            names.Children.Add(r.Name);
            names.Children.Add(r.Sub);
            Grid.SetColumn(names, 2);
            g.Children.Add(names);
            r.Cpu = Dropdown.Text("", 12, Theme.Secondary, false); r.Cpu.HorizontalAlignment = HorizontalAlignment.Right; r.Cpu.VerticalAlignment = VerticalAlignment.Center;
            r.Mem = Dropdown.Text("", 12, Theme.Secondary, false); r.Mem.HorizontalAlignment = HorizontalAlignment.Right; r.Mem.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(r.Cpu, 3); Grid.SetColumn(r.Mem, 4);
            g.Children.Add(r.Cpu); g.Children.Add(r.Mem);
            r.Box = new Border { Height = RowH, CornerRadius = new CornerRadius(9), Padding = new Thickness(8, 0, 8, 0), Background = Brushes.Transparent, Cursor = Cursors.Hand, Child = g };
            r.Box.MouseEnter += (s, e) => { if (!picked.Contains(r.Item.Exe)) r.Box.Background = Theme.FillHover; };
            r.Box.MouseLeave += (s, e) => Paint(r);
            r.Box.MouseLeftButtonUp += (s, e) => { Toggle(r.Item.Exe); cursor = list.Children.IndexOf(r.Box); };
            return r;
        }

        void Paint(Row r)
        {
            bool on = picked.Contains(r.Item.Exe), frozen = r.Item.FrozenFor > 0;
            r.Box.Background = on ? (Brush)IconColors.Brush(Color.FromArgb(70, 10, 132, 255)) : r.Box.IsMouseOver ? Theme.FillHover : Brushes.Transparent;
            r.Dot.Background = on ? (Brush)IconColors.Brush(IconColors.Blue) : Brushes.Transparent;
            r.Dot.BorderBrush = on ? (Brush)IconColors.Brush(IconColors.Blue) : Theme.Secondary;
            r.Name.Foreground = frozen ? (Brush)IconColors.Brush(IconColors.Red) : Theme.Primary;
            string sub = frozen ? "Not responding · " + Frozen(r.Item.FrozenFor) : "";
            if (r.Sub.Text != sub) { r.Sub.Text = sub; r.Sub.Visibility = frozen ? Visibility.Visible : Visibility.Collapsed; }
            string cpu = r.Item.Cpu < 0.5 ? "0%" : r.Item.Cpu < 10 ? r.Item.Cpu.ToString("0.0") + "%" : Math.Round(r.Item.Cpu) + "%";
            if (r.Cpu.Text != cpu) r.Cpu.Text = cpu;
            string mem = Bytes(r.Item.Mem);
            if (r.Mem.Text != mem) r.Mem.Text = mem;
        }

        void Toggle(string exe)
        {
            confirming = false; // (a new choice: ask again)
            if (!picked.Remove(exe)) picked.Add(exe);
            Row r;
            if (rows.TryGetValue(exe, out r)) Paint(r);
            Buttons();
        }

        // (called by every 1.5 s refresh too: it keeps a "Click to confirm" showing)
        void Buttons()
        {
            if (picked.Count == 0) confirming = false;
            bool host = picked.Any(IsHost);
            if (host && confirming && confirmRestart) confirming = false;
            ((TextBlock)quitButton.Child).Text = confirming && !confirmRestart ? "Click to confirm" : picked.Count > 1 ? "Force Quit " + picked.Count + " Apps" : "Force Quit";
            ((TextBlock)restartButton.Child).Text = confirming && confirmRestart ? "Click to confirm" : picked.Count > 1 ? "Restart " + picked.Count + " Apps" : "Restart App";
            quitButton.Opacity = picked.Count > 0 ? 1 : 0.4;
            restartButton.Opacity = picked.Count > 0 && !host ? 1 : 0.4;
            restartButton.ToolTip = host ? "Can't restart this: another program (Python, Java, a script) started it. Quit it and start it again yourself." : null;
            count.Text = picked.Count == 0 ? items.Count + (items.Count == 1 ? " app open" : " apps open") : picked.Count + " selected";
        }

        // Both buttons ask once more on the button itself ("Click to confirm", 3 s)
        bool confirmRestart;
        int confirmRun;
        void Ask(bool restart)
        {
            if (picked.Count == 0 || (restart && picked.Any(IsHost))) return;
            if (!confirming || confirmRestart != restart)
            {
                confirming = true;
                confirmRestart = restart;
                Buttons();
                int run = ++confirmRun;
                var back = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
                back.Tick += (s, e) => { back.Stop(); if (run == confirmRun && confirming && !closed) { confirming = false; Buttons(); } };
                back.Start();
                return;
            }
            confirming = false;
            Act(restart);
        }

        void Act(bool restart)
        {
            var chosen = items.Where(i => picked.Contains(i.Exe)).ToList();
            if (chosen.Count == 0) return;
            Log.Write("force quit: " + (restart ? "restart " : "end ") + chosen.Count + " app(s)");
            ThreadPool.QueueUserWorkItem(_ => { foreach (Item it in chosen) try { if (restart) Restart(it); else End(it); } catch (Exception e) { Log.Write(e); } });
            Finish();
        }

        void Again()
        {
            if (reading || closed) return;
            reading = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                List<Item> now = null;
                try { now = Read(); } catch (Exception e) { Log.Write(e); }
                Dispatcher.BeginInvoke(new Action(() => { reading = false; if (now == null || closed) return; items = now; Fill(); }));
            });
        }

        void Keys(object s, KeyEventArgs e)
        {
            var order = list.Children.OfType<Border>().Select(b => rows.Values.FirstOrDefault(r => r.Box == b)).Where(r => r != null).ToList();
            if (e.Key == Key.Escape) { Finish(); e.Handled = true; }
            else if ((e.Key == Key.Down || e.Key == Key.Up) && order.Count > 0)
            {
                if (cursor >= 0 && cursor < order.Count) Paint(order[cursor]);
                cursor = Math.Max(0, Math.Min(order.Count - 1, cursor + (e.Key == Key.Down ? 1 : -1)));
                order[cursor].Box.Background = Theme.FillHover2;
                order[cursor].Box.BringIntoView();
                e.Handled = true;
            }
            else if (e.Key == Key.Space && cursor >= 0 && cursor < order.Count) { Toggle(order[cursor].Item.Exe); e.Handled = true; }
            else if (e.Key == Key.Enter && !e.IsRepeat && picked.Count > 0) { Ask(false); e.Handled = true; }
        }

        void Finish() { if (closed) return; closed = true; tick.Stop(); SpringOut(0.95, Close); }

        // Self-check: frozen apps first, the sort, the wording
        public static string Check()
        {
            var a = new Item { Exe = "a", Cpu = 1, Mem = 900 << 20 };
            var b = new Item { Exe = "b", Cpu = 40, Mem = 100 << 20 };
            var c = new Item { Exe = "c", Cpu = 0, Mem = 50 << 20, FrozenFor = 12 };
            if (string.Join("", Sorted(new[] { a, b, c }, false).Select(i => i.Exe)) != "cab" || string.Join("", Sorted(new[] { a, b, c }, true).Select(i => i.Exe)) != "cba")
                return "force quit: order";
            if (Frozen(12.4) != "frozen 12 s" || Frozen(130) != "frozen 2 min" || Bytes(1536L << 20) != "1.5 GB" || Bytes(300L << 20) != "300 MB") return "force quit: wording";
            if (!IsNever("EXPLORER.EXE")) return "force quit: never Explorer";
            if (!IsHost(@"C:\Python312\pythonw.exe") || IsHost(@"C:\Program Files\App\app.exe")) return "force quit: host apps";
            var win = new Dictionary<int, string> { { 7, @"C:\Office\WINWORD.EXE" }, { 8, @"C:\TC\TOTALCMD64.EXE" } };
            if (!OwnApp(win, 7, @"C:\TC\TOTALCMD64.EXE") || OwnApp(win, 8, @"C:\TC\totalcmd64.exe") || OwnApp(win, 9, @"C:\TC\TOTALCMD64.EXE")) return "force quit: launched apps kept";
            return null;
        }

        // ---- interop

        static Dictionary<int, Tuple<int, string>> Snapshot()
        {
            var map = new Dictionary<int, Tuple<int, string>>();
            IntPtr snap = CreateToolhelp32Snapshot(0x2, 0); // TH32CS_SNAPPROCESS
            if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return map;
            try
            {
                var e = new PROCESSENTRY32W { dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W)) };
                for (bool ok = Process32FirstW(snap, ref e); ok; ok = Process32NextW(snap, ref e)) map[(int)e.th32ProcessID] = Tuple.Create((int)e.th32ParentProcessID, e.szExeFile);
            }
            finally { CloseHandle(snap); }
            return map;
        }

        static bool Usage(int pid, out long cpu, out long mem)
        {
            cpu = mem = 0;
            IntPtr h = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if (h == IntPtr.Zero) return false;
            try
            {
                long c, x, k, u;
                if (GetProcessTimes(h, out c, out x, out k, out u)) cpu = k + u;
                var m = new PROCESS_MEMORY_COUNTERS_EX { cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS_EX)) };
                if (K32GetProcessMemoryInfo(h, ref m, m.cb)) mem = (long)m.PrivateUsage;
                return true;
            }
            finally { CloseHandle(h); }
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct PROCESSENTRY32W
        {
            public uint dwSize, cntUsage, th32ProcessID; public IntPtr th32DefaultHeapID; public uint th32ModuleID, cntThreads, th32ParentProcessID; public int pcPriClassBase; public uint dwFlags;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szExeFile;
        }
        [StructLayout(LayoutKind.Sequential)]
        struct PROCESS_MEMORY_COUNTERS_EX { public uint cb, PageFaultCount; public UIntPtr PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage, QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage, PrivateUsage; }

        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32FirstW(IntPtr snap, ref PROCESSENTRY32W e);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32NextW(IntPtr snap, ref PROCESSENTRY32W e);
        [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
        [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
        [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr h, out long created, out long exited, out long kernel, out long user);
        [DllImport("kernel32.dll")] static extern bool K32GetProcessMemoryInfo(IntPtr h, ref PROCESS_MEMORY_COUNTERS_EX m, uint cb);
        [DllImport("user32.dll")] static extern bool IsHungAppWindow(IntPtr h);
    }
}
