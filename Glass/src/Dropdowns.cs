// macOS-style menu bar menus: each status icon (Wi-Fi, Bluetooth, battery, sound, Control Center, the hidden tray
// icons) opens its own glass panel under the bar. One Dropdown window class draws them all; the builders below
// fill it. A panel closes when you click elsewhere, press Esc, or click its icon again.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using Windows.Devices.WiFi;
using Windows.Networking.Connectivity;

namespace Glass
{
    public class Dropdown : GlassWindow
    {
        static Dropdown current;
        static string lastKey;
        static DateTime closedAt;
        public readonly StackPanel Body = new StackPanel { Margin = new Thickness(6) };
        readonly double width;
        readonly Action<Dropdown> fill;
        bool closing;

        public static readonly FontFamily Icons = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");

        // The menus' glass ("Mac frost", picked by the user from three): blur (capture shrink factor), tint (<0 darker), rim light
        public static readonly double[] Look = { 28, -0.18, 0.25 };
        static readonly Brush On = Theme.OnFill, Ink = Theme.OnInk;

        // Opens the panel for key under anchor (null = top right), or closes it if it's the one open
        public static void Toggle(string key, FrameworkElement anchor, double width, Action<Dropdown> fill)
        {
            if (current != null) { bool same = lastKey == key; current.Dismiss(); if (same) return; }
            else if (lastKey == key && (DateTime.UtcNow - closedAt).TotalMilliseconds < 350) return; // that click is what closed it
            lastKey = key;
            var d = new Dropdown(anchor, width, fill) { PassOutside = true };
            current = d;
            d.Closed += (s, e) => { if (current == d) current = null; closedAt = DateTime.UtcNow; };
            d.Rebuild();
            d.Show();
            d.Activate();
        }

        public static void CloseAll() { if (current != null) current.Dismiss(); }
        public static bool IsOpen { get { return current != null; } }

        Dropdown(FrameworkElement anchor, double width, Action<Dropdown> fill)
        {
            this.width = width;
            this.fill = fill;
            GpuSeeThrough = true; // (its spring and growing height were copied by the CPU each frame)
            Topmost = true;
            Milk = Look[1];
            Highlight = Look[2];
            Radius = 16;
            Soften = (int)Look[0];
            GlassWidth = width;
            // Long menus (Notification Center, many networks) scroll with the wheel or touchpad; the bar stays hidden like macOS
            Root.Children.Add(Theme.Rubber(new ScrollViewer { Content = Body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly }));
            double sw = SystemParameters.PrimaryScreenWidth, x = sw - 8 - width;
            if (anchor != null && PresentationSource.FromVisual(anchor) != null)
                x = anchor.PointToScreen(new Point(0, 0)).X / (MenuBar.Current != null ? MenuBar.Current.Dpi : App.SystemDpi);
            Left = Math.Max(6, Math.Min(sw - width - 6, x)) - Shadow;
            Top = (MenuBar.Current != null ? MenuBar.BarHeight : 0) + 5 - Shadow;
            Deactivated += (s, e) => Dismiss();
            KeyDown += (s, e) => { if (e.Key == Key.Escape) Dismiss(); };
            Loaded += (s, e) => SpringIn(0.95);
        }

        // Fills the panel again (after a switch changes, a scan finishes...) and fits its height to the content
        public void Rebuild()
        {
            Body.Children.Clear();
            try { fill(this); } catch (Exception e) { Log.Write(e); }
            Fit();
        }

        // Exact size from the content (letting WPF size these windows itself sometimes made them screen-wide)
        public void Fit()
        {
            Body.Measure(new Size(width, double.PositiveInfinity));
            double room = SystemParameters.PrimaryScreenHeight - (MenuBar.Current != null ? MenuBar.BarHeight : 0) - 24; // to just above the bottom edge
            double h = Math.Min(Body.DesiredSize.Height, room), was = Root.ActualHeight;
            int n = ++fits;
            // iPhone style: an open menu springs to its new height (the window takes the bigger size first, the glass follows)
            if (Theme.IPhone && IsVisible && !closing && was > 0 && Math.Abs(h - was) > 2)
            {
                Height = Math.Max(was, h) + Math.Abs(h - was) * 0.08 + 2 * Shadow; // (room for the spring's overshoot)
                var a = new System.Windows.Media.Animation.DoubleAnimation(was, h, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Spring() };
                a.Completed += (s, e) => { if (n != fits) return; Root.BeginAnimation(HeightProperty, null); Root.Height = h; Height = h + 2 * Shadow; };
                Root.BeginAnimation(HeightProperty, a);
                return;
            }
            Root.BeginAnimation(HeightProperty, null);
            Root.Height = h;
            Height = Root.Height + 2 * Shadow;
        }
        int fits; // (a newer Fit wins over a spring still running)

        public void Dismiss()
        {
            if (closing) return;
            closing = true;
            SpringOut(0.97, Close);
        }

        public void Add(UIElement e) { Body.Children.Add(e); }

        // ---------------------------------------------------------- pieces the menus are made of

        public static TextBlock Text(string s, double size, Brush color, bool bold)
        {
            return new TextBlock { Text = s, FontFamily = Theme.Text, FontSize = size, Foreground = color, FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        }

        public static TextBlock Glyph(string g, double size, Brush color)
        {
            return new TextBlock { Text = g, FontFamily = Icons, FontSize = size, Foreground = color, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
        }

        // Bold title on the left, an optional control (a switch, a percentage) on the right
        public static FrameworkElement Header(string title, UIElement right)
        {
            var dp = new DockPanel { Margin = new Thickness(10, 6, 8, 6) };
            if (right != null) { DockPanel.SetDock(right, System.Windows.Controls.Dock.Right); dp.Children.Add(right); }
            dp.Children.Add(Text(title, 13.5, Theme.Primary, true));
            return dp;
        }

        public static FrameworkElement Section(string title)
        {
            var t = Text(title, 11.5, Theme.Secondary, true);
            t.Margin = new Thickness(10, 8, 10, 3);
            return t;
        }

        public static FrameworkElement Info(string text)
        {
            var t = Text(text, 12.5, Theme.Secondary, false);
            t.Margin = new Thickness(10, 2, 10, 2);
            return t;
        }

        public static FrameworkElement Line()
        {
            return new Rectangle { Height = 1, Margin = new Thickness(10, 5, 10, 5), Fill = Theme.Faint };
        }

        // A menu row: round icon (glyph), name, detail on the right. click = null: not clickable
        public static Border Row(string glyph, string name, string detail, bool lit, Action click)
        {
            var dp = new DockPanel();
            if (glyph != null)
            {
                var c = new Grid { Width = 26, Height = 26, Margin = new Thickness(0, 0, 10, 0) };
                c.Children.Add(new Ellipse { Fill = lit ? On : Theme.FillHover });
                c.Children.Add(Glyph(glyph, 12, lit ? Ink : Theme.Primary));
                DockPanel.SetDock(c, System.Windows.Controls.Dock.Left);
                dp.Children.Add(c);
            }
            if (detail != null)
            {
                var d = Text(detail, 12, Theme.Secondary, false);
                d.Margin = new Thickness(8, 0, 0, 0);
                DockPanel.SetDock(d, System.Windows.Controls.Dock.Right);
                dp.Children.Add(d);
            }
            dp.Children.Add(Text(name, 13, Theme.Primary, false));
            var b = new Border { Padding = new Thickness(8, 4, 10, 4), CornerRadius = new CornerRadius(8), Child = dp };
            if (click == null) return b;
            Theme.Hover(b, Brushes.Transparent);
            b.Cursor = Cursors.Hand;
            b.MouseLeftButtonUp += (s, e) => { try { click(); } catch (Exception ex) { Log.Write(ex); } };
            return b;
        }

        // "… Settings…" at the bottom: closes the menu and opens that page of Windows Settings
        public static Border Link(string text, string target)
        {
            var b = Row(null, text, null, false, () => { CloseAll(); Catalog.Open(target); });
            b.Padding = new Thickness(10, 5, 10, 5);
            return b;
        }

        // macOS switch: white with a dark knob on the right when on
        public static Border Switch(bool on, Action flip)
        {
            var knob = new Ellipse { Width = 16, Height = 16, Fill = on ? Ink : Brushes.White, HorizontalAlignment = on ? HorizontalAlignment.Right : HorizontalAlignment.Left, Margin = new Thickness(2) };
            var b = new Border { Width = 36, Height = 20, CornerRadius = new CornerRadius(10), Background = on ? On : Theme.FillHover, Child = knob, Cursor = Cursors.Hand };
            b.MouseLeftButtonUp += (s, e) => { try { flip(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
            return b;
        }

        // A rounded card for Control Center modules
        public static Border Card(UIElement child)
        {
            return new Border { CornerRadius = new CornerRadius(16), Background = Theme.Fill, Padding = new Thickness(6), Margin = new Thickness(0, 0, 0, 8), Child = child };
        }
    }

    // ---------------------------------------------------------------- the menus

    public static class StatusMenus
    {
        // ---- Wi-Fi: on/off, the network you're on, nearby networks (click to join; new ones ask for the password)

        static WiFiAdapter adapter;
        static bool scanning;
        static DateTime scanned; // last scan finished: rescans at most every 15 s while the menu is open
        static HashSet<string> saved = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        static string joining, message; // network being joined and the last result line
        static WiFiAvailableNetwork askFor; // network whose password box is open

        public static void WiFi(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Wifi);
            speed.Stop(); // (Live starts it again while still connected)
            d.Add(Dropdown.Header("Wi-Fi", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Wifi); Later(d, 1200); })));
            if (Radios.Wifi != null && on)
            {
                int bars;
                string now = Net.Name(out bars);
                if (now != null && bars >= 0)
                {
                    d.Add(Dropdown.Section("Connected"));
                    d.Add(Dropdown.Row("", now, null, true, null));
                    Live(d);
                }
                Networks(d, now);
                if (message != null) d.Add(Dropdown.Info(message));
                if (adapter == null) Find(d);
                else if (!scanning && askFor == null && (DateTime.UtcNow - scanned).TotalSeconds > 15) Scan(d); // never while you type a password
            }
            Tools(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Wi-Fi Settings…", "ms-settings:network-wifi"));
        }

        // Live ↓/↑ speed and link details under the network you're on. The interface and netsh's details are read once
        // per open off the UI thread; the byte counters are sampled each second only while this menu is open.
        static readonly System.Windows.Threading.DispatcherTimer speed = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        static System.Net.NetworkInformation.NetworkInterface nic;
        static long lastRx, lastTx;
        static DateTime lastAt;
        static string rates, details;
        static TextBlock ratesLabel, detailsLabel; // the ones in the current build of the menu (a scan rebuilds it)
        static Dropdown liveFor;

        static void Live(Dropdown d)
        {
            if (liveFor != d)
            {
                liveFor = d;
                nic = null;
                rates = "↓ …   ↑ …";
                details = "…";
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    var n = NetTools.Active();
                    string s = NetTools.Details(n);
                    d.Dispatcher.BeginInvoke(new Action(() => { if (liveFor != d) return; nic = n; details = s; detailsLabel.Text = s; lastAt = DateTime.MinValue; Sample(null, null); }));
                });
            }
            d.Add(ratesLabel = Under(rates));
            d.Add(detailsLabel = Under(details));
            speed.Tick -= Sample;
            speed.Tick += Sample;
            speed.Start();
            d.Closed -= StopLive;
            d.Closed += StopLive;
        }

        static TextBlock Under(string text)
        {
            var t = (TextBlock)Dropdown.Info(text);
            t.FontSize = 11.5;
            t.Margin = new Thickness(44, 0, 10, 1); // lined up with the network name above
            return t;
        }

        static void Sample(object s, EventArgs e)
        {
            long rx, tx;
            DateTime at = DateTime.UtcNow;
            if (nic == null || !NetTools.Bytes(nic, out rx, out tx)) return;
            if (lastAt != DateTime.MinValue)
            {
                double sec = Math.Max(0.1, (at - lastAt).TotalSeconds);
                ratesLabel.Text = rates = "↓ " + NetTools.Rate(Math.Max(0, rx - lastRx) / sec) + "   ↑ " + NetTools.Rate(Math.Max(0, tx - lastTx) / sec);
            }
            lastRx = rx; lastTx = tx; lastAt = at;
        }

        static void StopLive(object s, EventArgs e) { speed.Stop(); nic = null; liveFor = null; }

        // Network tools: each runs off the UI thread and shows its result in its row for a few seconds;
        // the ones that drop the connection (Renew, Reset) want a second click
        static readonly Dictionary<string, string> toolStatus = new Dictionary<string, string>();
        static readonly Dictionary<string, TextBlock> toolLabels = new Dictionary<string, TextBlock>();
        const string Confirm = "Click again to confirm", Working = "Working…";

        static Dropdown toolsOpenIn; // folded each time the menu opens; a click on the row unfolds them in this menu

        static void Tools(Dropdown d)
        {
            bool open = toolsOpenIn == d;
            d.Add(Dropdown.Row(null, "Network Tools", open ? "⌄" : "›", false, () => { toolsOpenIn = open ? null : d; d.Rebuild(); }));
            if (!open) return;
            Tool(d, "", "Flush DNS", "", false, NetTools.FlushDns);
            Tool(d, "", "Renew IP", "drops Wi-Fi a few seconds", true, NetTools.RenewIp);
            Tool(d, "", "Reset Winsock…", "needs a restart", true, NetTools.ResetWinsock);
            Tool(d, "", "Copy IP Address", "", false, null);
            d.Add(Dropdown.Row("", "Speed Test", "fast.com", false, () => { Dropdown.CloseAll(); Catalog.Open("https://fast.com"); }));
        }

        // work == null: Copy IP Address (the clipboard wants the UI thread)
        static void Tool(Dropdown d, string glyph, string name, string hint, bool confirm, Func<string> work)
        {
            string status;
            toolStatus.TryGetValue(name, out status);
            Border row = Dropdown.Row(glyph, name, status ?? hint, false, () =>
            {
                string now;
                toolStatus.TryGetValue(name, out now);
                if (now == Working) return;
                if (work == null)
                {
                    string ip = NetTools.Ip(NetTools.Active());
                    try { if (ip == null) throw new InvalidOperationException("no IPv4 address"); Clipboard.SetText(ip); ToolStatus(name, "Copied " + ip, 3000); }
                    catch (Exception ex) { Log.Write(ex); ToolStatus(name, "Failed", 3000); }
                    return;
                }
                if (confirm && now != Confirm) { ToolStatus(name, Confirm, 4000); return; }
                ToolStatus(name, Working, 0);
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    string r;
                    try { r = work(); } catch (Exception ex) { Log.Write(ex); r = "Failed"; }
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => ToolStatus(name, r, r == "Restart to finish" ? 0 : 4000)));
                });
            });
            var label = (TextBlock)((DockPanel)row.Child).Children[1]; // the detail on the right
            label.Tag = hint;
            toolLabels[name] = label;
            d.Add(row);
        }

        // Shows text in the tool's row; after ms (> 0) it goes back to the hint unless something replaced it
        static void ToolStatus(string name, string text, int ms)
        {
            toolStatus[name] = text;
            TextBlock label;
            if (toolLabels.TryGetValue(name, out label)) label.Text = text ?? (string)label.Tag;
            if (ms <= 0) return;
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); string cur; if (toolStatus.TryGetValue(name, out cur) && cur == text) ToolStatus(name, null, 0); };
            t.Start();
        }

        static void Networks(Dropdown d, string current)
        {
            if (adapter == null || adapter.NetworkReport == null) { d.Add(Dropdown.Info(scanning ? "Looking for networks…" : "Wi-Fi adapter not available")); return; }
            var nets = adapter.NetworkReport.AvailableNetworks
                .Where(n => !string.IsNullOrEmpty(n.Ssid) && n.Ssid != current)
                .GroupBy(n => n.Ssid).Select(g => g.OrderByDescending(n => n.SignalBars).First())
                .OrderByDescending(n => n.SignalBars).Take(10).ToList();
            if (nets.Count == 0) { d.Add(Dropdown.Section("Other Networks")); d.Add(Dropdown.Info(scanning ? "Looking for networks…" : "No networks found (Location must be on for apps)")); return; }
            // Networks you've joined before first, like macOS
            var known = nets.Where(n => saved.Contains(n.Ssid)).ToList();
            if (known.Count > 0) { d.Add(Dropdown.Section("Known Networks")); foreach (WiFiAvailableNetwork n in known) NetworkRow(d, n); }
            if (known.Count < nets.Count) { d.Add(Dropdown.Section("Other Networks")); foreach (WiFiAvailableNetwork n in nets.Except(known)) NetworkRow(d, n); }
        }

        static void NetworkRow(Dropdown d, WiFiAvailableNetwork n)
        {
            {
                WiFiAvailableNetwork net = n;
                string detail = joining == n.Ssid ? "Joining…" : Secured(n) ? "\U0001F512" : null;
                Border row = Dropdown.Row("", n.Ssid, detail, false, () => Join(d, net, null));
                ((TextBlock)((Grid)((DockPanel)row.Child).Children[0]).Children[1]).Opacity = 0.35 + 0.13 * n.SignalBars; // fainter = weaker
                d.Add(row);
                if (askFor != null && askFor.Ssid == n.Ssid) d.Add(PasswordBox(d, net));
            }
        }

        static bool Secured(WiFiAvailableNetwork n)
        {
            var t = n.SecuritySettings.NetworkAuthenticationType;
            return t != NetworkAuthenticationType.Open80211 && t != NetworkAuthenticationType.None;
        }

        // The password field under a network: Enter or Join connects; the password only goes to Windows
        static FrameworkElement PasswordBox(Dropdown d, WiFiAvailableNetwork net)
        {
            var box = new System.Windows.Controls.PasswordBox { Height = 28, FontSize = 13, Padding = new Thickness(8, 4, 8, 4), Background = Theme.FillHover, Foreground = Theme.Primary, CaretBrush = Theme.Primary, BorderThickness = new Thickness(0), VerticalContentAlignment = VerticalAlignment.Center };
            Action join = () => { if (box.Password.Length > 0) Join(d, net, box.Password); };
            box.KeyDown += (s, e) => { if (e.Key == Key.Enter) join(); };
            var button = Dropdown.Row(null, "Join", null, true, join);
            button.Margin = new Thickness(6, 0, 0, 0);
            button.Background = Theme.FillHover;
            DockPanel.SetDock(button, System.Windows.Controls.Dock.Right);
            var dp = new DockPanel { Margin = new Thickness(44, 2, 10, 6) };
            dp.Children.Add(button);
            dp.Children.Add(new Border { CornerRadius = new CornerRadius(7), ClipToBounds = true, Child = box });
            d.Dispatcher.BeginInvoke(new Action(() => box.Focus()), System.Windows.Threading.DispatcherPriority.Input);
            return dp;
        }

        // Saved and open networks join straight away; a new secured one shows the password field first
        static void Join(Dropdown d, WiFiAvailableNetwork net, string password)
        {
            if (password == null && Secured(net) && !saved.Contains(net.Ssid)) { askFor = net; message = null; d.Rebuild(); return; }
            joining = net.Ssid;
            message = null;
            askFor = null;
            d.Rebuild();
            global::Windows.Foundation.IAsyncOperation<WiFiConnectionResult> op;
            try
            {
                op = password == null
                    ? adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic)
                    : adapter.ConnectAsync(net, WiFiReconnectionKind.Automatic, new global::Windows.Security.Credentials.PasswordCredential { Password = password });
            }
            catch (Exception e) { Log.Write(e); joining = null; message = "Couldn't join " + net.Ssid; d.Rebuild(); return; } // (it stayed on "Joining..." forever)
            WinRt.Then(op, r =>
            {
                joining = null;
                switch (r.ConnectionStatus)
                {
                    case WiFiConnectionStatus.Success: message = null; saved.Add(net.Ssid); d.Dismiss(); return;
                    case WiFiConnectionStatus.InvalidCredential: message = "Wrong password for " + net.Ssid; askFor = net; break;
                    case WiFiConnectionStatus.NetworkNotAvailable: message = net.Ssid + " is out of range"; break;
                    case WiFiConnectionStatus.Timeout: message = "Couldn't reach " + net.Ssid + " (timed out)"; break;
                    default: message = "Couldn't join " + net.Ssid + " (try Wi-Fi Settings)"; break;
                }
                d.Rebuild();
            }, () => { joining = null; message = "Couldn't join " + net.Ssid; d.Rebuild(); });
        }

        // The Wi-Fi adapter (once), then a fresh scan
        static void Find(Dropdown d)
        {
            scanning = true;
            ThreadPool.QueueUserWorkItem(_ => LoadSaved());
            WinRt.Then(WiFiAdapter.RequestAccessAsync(), access =>
            {
                if (access != WiFiAccessStatus.Allowed) { scanning = false; message = "Glass isn't allowed to use Wi-Fi (Settings > Privacy > Location)"; Later(d, 0); return; }
                WinRt.Then(WiFiAdapter.FindAllAdaptersAsync(), list =>
                {
                    adapter = list.FirstOrDefault();
                    scanning = false;
                    if (adapter != null) Scan(d); else Later(d, 0);
                });
            });
        }

        static void Scan(Dropdown d)
        {
            scanning = true;
            WinRt.Then(adapter.ScanAsync(), () => { scanning = false; scanned = DateTime.UtcNow; if (askFor == null) Later(d, 0); }); // (a redraw would wipe a password being typed)
        }

        // Names of saved Wi-Fi networks ("All User Profile : Home5G"; English Windows wording)
        static void LoadSaved()
        {
            try
            {
                var p = Process.Start(new ProcessStartInfo("netsh.exe", "wlan show profiles") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true });
                string output = p.StandardOutput.ReadToEnd();
                p.WaitForExit(3000);
                var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (Match m in Regex.Matches(output, @"Profile\s*:\s*(.+?)\s*$", RegexOptions.Multiline)) names.Add(m.Groups[1].Value);
                saved = names;
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Rebuild the panel after ms (if it's still open)
        static void Later(Dropdown d, int ms)
        {
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(Math.Max(1, ms)) };
            t.Tick += (s, e) => { t.Stop(); if (d.IsVisible) d.Rebuild(); };
            t.Start();
        }

        // ---- Bluetooth: on/off, paired devices (click headphones to connect/disconnect), nearby devices to pair (BtConnect.cs)

        static List<KeyValuePair<string, int>> btLevels = new List<KeyValuePair<string, int>>();
        static DateTime btLevelsAt;

        public static void Bluetooth(Dropdown d)
        {
            Radios.Load();
            bool on = Radios.On(Radios.Bt);
            d.Add(Dropdown.Header("Bluetooth", Dropdown.Switch(on, () => { Radios.Toggle(Radios.Bt); Later(d, 1200); })));
            if (on)
            {
                BtConnect.Open(d);
                // (read at most every 5 s: the menu rebuilds up to twice a second while it scans for nearby devices)
                if ((DateTime.UtcNow - btLevelsAt).TotalSeconds > 5) { btLevels = Glass.Bluetooth.Levels(); btLevelsAt = DateTime.UtcNow; }
                var levels = btLevels;
                // One row per device (some pair as both classic and LE), connected ones first
                var mine = Glass.Bluetooth.Paired().GroupBy(p => p.Item2).Select(g => g.OrderByDescending(p => p.Item4).First())
                    .OrderByDescending(p => p.Item4).ThenBy(p => p.Item2).ToList();
                d.Add(Dropdown.Section("My Devices"));
                foreach (var p in mine)
                {
                    var dev = p;
                    string glyph = BtConnect.Audio.Contains(p.Item3) ? "\uE7F6" : Regex.IsMatch(p.Item2, "controller|gamepad", RegexOptions.IgnoreCase) ? "\uE7FC" : "\uE702";
                    int level = -1;
                    foreach (KeyValuePair<string, int> l in levels) if (Glass.Bluetooth.Same(l.Key, p.Item2)) level = l.Value;
                    string detail = BtConnect.Status(p.Item1, p.Item4) ?? (p.Item4 ? (level >= 0 ? level + "%" : "Connected") : null);
                    Border row = Dropdown.Row(glyph, p.Item2, detail, p.Item4, () => BtConnect.Click(dev.Item1, dev.Item3, dev.Item4));
                    if (!p.Item4) row.Opacity = 0.6; // not connected: dimmer, like macOS
                    d.Add(row);
                }
                if (mine.Count == 0) d.Add(Dropdown.Info("No paired devices"));
                var names = new HashSet<string>(mine.Select(p => p.Item2), StringComparer.OrdinalIgnoreCase); // (paired devices also advertise over LE)
                var near = BtConnect.Nearby().Where(i => !names.Contains(i.Name)).Take(8).ToList();
                d.Add(Dropdown.Section("Nearby Devices"));
                foreach (var i in near) { var dev = i; d.Add(Dropdown.Row("\uE702", i.Name, BtConnect.Status(i.Id, false), false, () => BtConnect.Pair(dev))); }
                if (near.Count == 0) d.Add(Dropdown.Info("Looking for devices…"));
            }
            else BtConnect.Stop();
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Bluetooth Settings…", "ms-settings:bluetooth"));
        }

        // ---- Battery: level, power source, time left, the power mode (from G-Helper), settings

        public static void Battery(Dropdown d)
        {
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            int pct = (int)Math.Round(ps.BatteryLifePercent * 100);
            bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            bool charging = (ps.BatteryChargeStatus & System.Windows.Forms.BatteryChargeStatus.Charging) != 0;
            d.Add(Dropdown.Header("Battery", Dropdown.Text(pct + "%", 13.5, Theme.Primary, true)));
            d.Add(Dropdown.Info("Power Source: " + (plugged ? "Power Adapter" : "Battery")));
            if (plugged) d.Add(Dropdown.Info(Charge.Status(pct, charging)));
            else if (ps.BatteryLifeRemaining > 0) d.Add(Dropdown.Info(ps.BatteryLifeRemaining / 3600 + " h " + ps.BatteryLifeRemaining % 3600 / 60 + " min remaining"));
            string mode = PowerMode();
            if (mode != null)
            {
                d.Add(Dropdown.Section("Power Mode"));
                TrayIcon picker = ModePicker();
                d.Add(Dropdown.Row("", mode, picker != null ? "Change" : null, true, picker == null ? (Action)null : () => { Dropdown.CloseAll(); POINT p; Native.GetCursorPos(out p); TrayService.Click(picker, false, p); }));
            }
            Energy.AddTo(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Battery Settings…", "ms-settings:batterysaver"));
        }

        public static TrayIcon ModePicker()
        {
            return TrayService.Shown.FirstOrDefault(t => t.Exe.EndsWith("\\ModePicker.exe", StringComparison.OrdinalIgnoreCase));
        }

        // G-Helper's active mode, read from its config (names as ModePicker shows them)
        public static string PowerMode()
        {
            switch (Charge.GHelper("performance_mode"))
            {
                case -1: return null;
                case 0: return "Gaming";
                case 1: return "Turbo";
                case 2: return "Silent";
                case 3: return "Work";
                case 4: return "Max Battery";
                case 5: return "Gaming on battery";
                default: return "Custom";
            }
        }

        // ---- Sound: volume, per-app volume, outputs and microphones (click switches the default in place)

        public static void Sound(Dropdown d)
        {
            d.Add(Dropdown.Header("Sound", null));
            var slider = new PillSlider("") { Margin = new Thickness(10, 2, 10, 6) };
            slider.Set(Volume.Level, false);
            slider.Changed = v => { Volume.Level = v; slider.Glyph = v < 0.01 ? "" : ""; };
            d.Add(slider);
            var more = Dropdown.Row(null, "Apps", showApps ? "" : "", false, () => { showApps = !showApps; d.Rebuild(); }); // chevron down / right
            var chevron = (TextBlock)((DockPanel)more.Child).Children[0];
            chevron.FontFamily = Dropdown.Icons;
            chevron.FontSize = 10;
            more.Padding = new Thickness(10, 5, 10, 5);
            d.Add(more);
            d.Closed -= FreeApps;
            d.Closed += FreeApps;
            if (showApps)
            {
                List<Volume.AppAudio> apps = Volume.Apps();
                foreach (Volume.AppAudio a in apps) d.Add(AppRow(a));
                if (apps.Count == 0) d.Add(Dropdown.Info("No apps are using sound"));
            }
            d.Add(Dropdown.Section("Output"));
            foreach (Tuple<string, bool, string> o in Volume.Devices(false))
            {
                string id = o.Item3;
                d.Add(Dropdown.Row(o.Item1.IndexOf("Headphone", StringComparison.OrdinalIgnoreCase) >= 0 || o.Item1.IndexOf("WH-", StringComparison.OrdinalIgnoreCase) >= 0 ? "\uE7F6" : "\uE7F5",
                    o.Item1, o.Item2 ? "\u2713" : null, o.Item2, () => { Volume.SetDefault(id); d.Rebuild(); }));
            }
            Input(d);
            d.Add(Dropdown.Line());
            d.Add(Dropdown.Link("Sound Settings…", "ms-settings:sound"));
        }

        static bool showApps; // the per-app list under the volume slider, unfolded or not (kept between opens)
        static void FreeApps(object s, EventArgs e) { Volume.ReleaseApps(); }

        // Microphones (click = make it the default), then the default one's mute button and live level
        static readonly System.Windows.Threading.DispatcherTimer meter = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(66) };
        static EventHandler meterTick;

        static void Input(Dropdown d)
        {
            var mics = Volume.Devices(true);
            d.Add(Dropdown.Section("Input"));
            foreach (Tuple<string, bool, string> m in mics)
            {
                string id = m.Item3;
                d.Add(Dropdown.Row("", m.Item1, m.Item2 ? "✓" : null, m.Item2, () => { Volume.SetDefault(id); d.Rebuild(); }));
            }
            if (mics.Count == 0) { d.Add(Dropdown.Info("No microphone")); meter.Stop(); return; }
            Volume.WatchMic();
            bool muted = Volume.MicMuted;
            var glyph = Dropdown.Glyph(muted ? "" : "", 13, Theme.Primary); // mic off / mic
            var mute = Theme.Hover(new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = glyph, Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 8, 0), ToolTip = "Mute microphone" }, Brushes.Transparent);
            var level = new Border { Height = 6, Width = 0, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left, Background = Theme.Primary };
            var track = new Grid { VerticalAlignment = VerticalAlignment.Center, Opacity = muted ? 0.35 : 1 };
            track.Children.Add(new Border { Height = 6, CornerRadius = new CornerRadius(3), Background = Theme.FillHover });
            track.Children.Add(level);
            mute.MouseLeftButtonUp += (s, e) => { muted = !muted; Volume.SetMicMute(muted); glyph.Text = muted ? "" : ""; track.Opacity = muted ? 0.35 : 1; e.Handled = true; };
            var dp = new DockPanel { Margin = new Thickness(8, 2, 14, 4) };
            DockPanel.SetDock(mute, System.Windows.Controls.Dock.Left);
            dp.Children.Add(mute);
            dp.Children.Add(track);
            d.Add(dp);
            // Polled only while this menu is open; square root so normal speech (peaks ~0.05-0.3) moves the bar visibly
            meter.Tick -= meterTick;
            meterTick = (s, e) => level.Width = track.ActualWidth * Math.Sqrt(Math.Min(1, Volume.MicPeak()));
            meter.Tick += meterTick;
            meter.Start();
            d.Closed -= StopMeter;
            d.Closed += StopMeter;
        }

        static void StopMeter(object s, EventArgs e) { meter.Stop(); Volume.ReleaseMeter(); }

        // App icon, its name over its own slider, a mute button; changes apply as you drag
        static FrameworkElement AppRow(Volume.AppAudio a)
        {
            ImageSource img = a.Path != null ? Icons.Get(a.Path, 48) : null; // (drawn at 22 units = 44 px here)
            FrameworkElement icon = a.Name == Friday.Name ? Friday.Logo(20, Theme.Primary)
                : img != null ? new Image { Source = img, Width = 22, Height = 22 } : (FrameworkElement)Dropdown.Glyph("", 16, Theme.Primary);
            icon.Width = 22;
            icon.VerticalAlignment = VerticalAlignment.Bottom; // level with the slider, under the name
            icon.Margin = new Thickness(0, 0, 10, 0);
            bool muted = a.Muted;
            var slider = new PillSlider("") { Height = 22, Opacity = muted ? 0.45 : 1 };
            slider.Set(a.Level, false);
            var glyph = Dropdown.Glyph(muted ? "" : "", 13, Theme.Primary);
            var mute = Theme.Hover(new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Child = glyph, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(6, 0, 0, -3) }, Brushes.Transparent);
            Action<bool> setMute = m => { muted = a.Muted = m; glyph.Text = m ? "" : ""; slider.Opacity = m ? 0.45 : 1; };
            mute.MouseLeftButtonUp += (s, e) => { setMute(!muted); e.Handled = true; };
            slider.Changed = v => { a.Level = v; if (muted && v > 0) setMute(false); }; // dragging unmutes, like Windows' mixer
            var dp = new DockPanel { Margin = new Thickness(10, 2, 10, 4) };
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(mute, System.Windows.Controls.Dock.Right);
            dp.Children.Add(icon);
            dp.Children.Add(mute);
            var stack = new StackPanel();
            var name = Dropdown.Text(a.Name, 12, Theme.Secondary, false);
            name.Margin = new Thickness(2, 0, 0, 2);
            stack.Children.Add(name);
            stack.Children.Add(slider);
            dp.Children.Add(stack);
            return dp;
        }
    }

    // ---------------------------------------------------------------- Control Center (macOS layout)

    public static class ControlCenter
    {
        public static void Toggle() { Dropdown.Toggle("cc", null, 340, Fill); }

        static void Fill(Dropdown d)
        {
            Radios.Load();
            // Top: connectivity (left) and four switches (right), like macOS
            var top = new Grid { Margin = new Thickness(0, 0, 0, 8) };
            top.ColumnDefinitions.Add(new ColumnDefinition());
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
            top.ColumnDefinitions.Add(new ColumnDefinition());
            int bars;
            string net = Net.Name(out bars);
            bool wifi = Radios.On(Radios.Wifi), bt = Radios.On(Radios.Bt), plane = Toggles.Airplane, spot = Toggles.HotspotOn;
            var conn = new StackPanel();
            conn.Children.Add(Toggle("", "Wi-Fi", Radios.Wifi == null ? "Not found" : !wifi ? "Off" : net ?? "Not connected", wifi,
                () => { Radios.Toggle(Radios.Wifi); Again(d); }, () => Open("wifi")));
            conn.Children.Add(Toggle("", "Bluetooth", Radios.Bt == null ? "Not found" : bt ? "On" : "Off", bt,
                () => { Radios.Toggle(Radios.Bt); Again(d); }, () => Open("bt")));
            conn.Children.Add(Toggle("", "Airplane Mode", plane ? "On" : "Off", plane, () => { Toggles.FlipAirplane(); Again(d); }, null));
            conn.Children.Add(Toggle("", "Hotspot", spot ? "Sharing" : "Off", spot, () => Toggles.FlipHotspot(() => Again(d)), () => { Dropdown.CloseAll(); Catalog.Open("ms-settings:network-mobilehotspot"); }));
            var left = Dropdown.Card(conn);
            left.Margin = new Thickness(0);
            top.Children.Add(left);
            bool saver = Toggles.EnergySaver || Toggles.EnergySaverWanted;
            var grid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 2, Rows = 2, VerticalAlignment = VerticalAlignment.Center };
            grid.Children.Add(Switch("", Focus.Mode == "" ? "Focus" : Focus.Name(Focus.Mode), Focus.Mode != "", Focus.Open)); // Do Not Disturb, Work, Gaming, Sleep
            grid.Children.Add(Switch("", "Night Light", Toggles.NightLight, () => { Toggles.FlipNightLight(); Again(d); }));
            grid.Children.Add(Switch("", Toggles.Plugged && saver ? "Saver (battery)" : "Energy Saver", saver, () => { Toggles.FlipEnergySaver(); Again(d); }));
            grid.Children.Add(Switch("", "Nearby Share", Toggles.NearbyShare, () => { Toggles.FlipNearbyShare(); d.Rebuild(); }));
            var right = Dropdown.Card(grid);
            right.Margin = new Thickness(0);
            Grid.SetColumn(right, 2);
            top.Children.Add(right);
            d.Add(top);

            // Actions: one tap each
            var acts = new System.Windows.Controls.Primitives.UniformGrid { Columns = 4 };
            acts.Children.Add(Shortcut("", "Cast", () => MenuBar.Keys(0x5B, 0x4B)));                // Win+K
            acts.Children.Add(Shortcut("", "Project", () => MenuBar.Keys(0x5B, 0x50)));             // Win+P
            acts.Children.Add(Shortcut("", "Screenshot", () => MenuBar.Keys(0x5B, 0x10, 0x53)));    // Win+Shift+S
            acts.Children.Add(Shortcut("", "Captions", () => MenuBar.Keys(0x5B, 0x11, 0x4C)));       // Win+Ctrl+L
            acts.Children.Add(Shortcut("", "Keyboard", () => MenuBar.Keys(0x5B, 0x20)));            // Win+Space
            acts.Children.Add(Shortcut("", "Accessibility", () => Catalog.Open("ms-settings:easeofaccess")));
            TrayIcon picker = StatusMenus.ModePicker();
            acts.Children.Add(Shortcut("", "Modes", () => { if (picker != null) { POINT p; Native.GetCursorPos(out p); TrayService.Click(picker, false, p); } }));
            acts.Children.Add(Shortcut("", "Settings", () => Catalog.Open("ms-settings:")));
            d.Add(Dropdown.Card(acts));

            var display = new PillSlider("");
            display.Changed = v => Brightness.Set((int)Math.Round(v * 100));
            ThreadPool.QueueUserWorkItem(_ => { int b = Brightness.Get(); d.Dispatcher.BeginInvoke(new Action(() => { if (b >= 0) display.Set(b / 100.0, false); else display.IsEnabled = false; })); });
            d.Add(Module("Display", display, null));

            var sound = new PillSlider("");
            sound.Set(Volume.Level, false);
            sound.Glyph = sound.Value < 0.01 ? "" : "";
            sound.Changed = v => { Volume.Level = v; sound.Glyph = v < 0.01 ? "" : ""; };
            d.Add(Module("Sound", sound, () => Open("sound")));

            // Glass: one slider for every glass surface, clear (left) to tinted (right), live while you drag
            var tint = new PillSlider("");
            tint.Set(GlassWindow.Tint, false);
            tint.Changed = GlassWindow.SetTint;
            d.Add(Module("Glass", tint, null));

            // Appearance: Dark / Light / Auto (sunrise to sunset); Glass and Windows follow
            string[] modes = { "dark", "light", "auto" };
            d.Add(Module("Appearance", Chips(new[] { "Dark", "Light", "Auto" }, Array.IndexOf(modes, Appearance.Mode), i => { Appearance.Set(modes[i]); d.Rebuild(); }), null));

            // Keyboard light: Off / Low / Med / High (G-Helper restores its own level on plug/unplug and wake)
            d.Add(Module("Keyboard Light", Chips(new[] { "Off", "Low", "Med", "High" }, KeyboardLight.Level, i => { KeyboardLight.Set(i); d.Rebuild(); }), null));

            // Keep awake: no sleep and the screen stays on, for an hour, while plugged in, or until switched off
            d.Add(Module("☕ Keep Awake", Chips(new[] { "Off", "1 hour", "Plugged", "Always" }, Toggles.Awake, i => { Toggles.SetAwake(i); d.Rebuild(); }), null));

            var playing = new NowPlaying();
            d.Add(playing.Card);

            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            int pct = (int)Math.Round(ps.BatteryLifePercent * 100);
            bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            var batt = Dropdown.Row("", "Battery", pct + "%" + (plugged ? " · plugged in" : ""), false, () => Open("battery"));
            d.Add(Dropdown.Card(batt));

        }

        static void Open(string which) { if (MenuBar.Current != null) MenuBar.Current.Open(which); }

        static void Again(Dropdown d)
        {
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1200) };
            t.Tick += (s, e) => { t.Stop(); if (d.IsVisible) d.Rebuild(); };
            t.Start();
        }

        // Round on/off button, name and status; the button switches it, the name opens its own menu
        static FrameworkElement Toggle(string glyph, string name, string status, bool on, Action flip, Action more)
        {
            var row = Dropdown.Row(glyph, name, null, on, more);
            var dp = (DockPanel)row.Child;
            var circle = (FrameworkElement)dp.Children[0];
            circle.Width = circle.Height = 32;
            circle.Cursor = Cursors.Hand;
            circle.MouseLeftButtonUp += (s, e) => { flip(); e.Handled = true; };
            var label = (TextBlock)dp.Children[dp.Children.Count - 1];
            dp.Children.Remove(label);
            var stack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            label.FontWeight = FontWeights.SemiBold;
            stack.Children.Add(label);
            stack.Children.Add(Dropdown.Text(status, 11.5, Theme.Secondary, false));
            dp.Children.Add(stack);
            row.Padding = new Thickness(6, 6, 6, 6);
            return row;
        }

        // A round on/off switch with its name under it; white when on. Stays open so you see it change.
        static FrameworkElement Switch(string glyph, string name, bool on, Action flip)
        {
            var c = new Grid { Width = 38, Height = 38 };
            c.Children.Add(new Ellipse { Fill = on ? Theme.OnFill : Theme.FillHover });
            c.Children.Add(Dropdown.Glyph(glyph, 15, on ? Theme.OnInk : Theme.Primary));
            var stack = new StackPanel { Cursor = Cursors.Hand, Background = Brushes.Transparent, Margin = new Thickness(0, 4, 0, 4) };
            stack.Children.Add(c);
            var t = Dropdown.Text(name, 10.5, Theme.Secondary, false);
            t.HorizontalAlignment = HorizontalAlignment.Center;
            t.Margin = new Thickness(0, 3, 0, 0);
            stack.Children.Add(t);
            stack.MouseLeftButtonUp += (s, e) => { try { flip(); } catch (Exception ex) { Log.Write(ex); } };
            return stack;
        }

        static FrameworkElement Shortcut(string glyph, string name, Action run)
        {
            var c = new Grid { Width = 34, Height = 34 };
            var fill = new Ellipse { Fill = Theme.FillHover };
            c.Children.Add(fill);
            c.Children.Add(Dropdown.Glyph(glyph, 14, Theme.Primary));
            var stack = new StackPanel { Cursor = Cursors.Hand, Background = Brushes.Transparent, Margin = new Thickness(0, 4, 0, 4) };
            stack.Children.Add(c);
            var t = Dropdown.Text(name, 10.5, Theme.Secondary, false);
            t.HorizontalAlignment = HorizontalAlignment.Center;
            t.Margin = new Thickness(0, 3, 0, 0);
            stack.Children.Add(t);
            stack.MouseEnter += (s, e) => fill.Fill = Theme.FillHover2;
            stack.MouseLeave += (s, e) => fill.Fill = Theme.FillHover;
            stack.MouseLeftButtonUp += (s, e) => { Dropdown.CloseAll(); run(); };
            return stack;
        }

        // A row of pill choices, the chosen one (index on, -1 none) lit; pick gets the index
        static FrameworkElement Chips(string[] names, int on, Action<int> pick)
        {
            var row = new System.Windows.Controls.Primitives.UniformGrid { Columns = names.Length, Margin = new Thickness(2, 0, 2, 0) };
            for (int i = 0; i < names.Length; i++)
            {
                int k = i;
                var chip = new Border { Height = 28, Margin = new Thickness(2, 0, 2, 0), CornerRadius = new CornerRadius(14), Background = i == on ? Theme.FillHover2 : Theme.Fill, Cursor = Cursors.Hand, Child = Dropdown.Text(names[i], 12.5, Theme.Primary, i == on) };
                ((TextBlock)chip.Child).HorizontalAlignment = HorizontalAlignment.Center;
                chip.MouseLeftButtonUp += (s, e) => { try { pick(k); } catch (Exception ex) { Log.Write(ex); } };
                row.Children.Add(chip);
            }
            return row;
        }

        // A titled card around a slider; the title row opens that menu (more = null: plain title)
        static FrameworkElement Module(string title, UIElement content, Action more)
        {
            var stack = new StackPanel();
            var head = Dropdown.Row(null, title, more != null ? "›" : null, false, more);
            ((TextBlock)((DockPanel)head.Child).Children[((DockPanel)head.Child).Children.Count - 1]).FontWeight = FontWeights.SemiBold;
            head.Padding = new Thickness(6, 2, 6, 4);
            stack.Children.Add(head);
            stack.Children.Add(content);
            var card = Dropdown.Card(stack);
            card.Padding = new Thickness(8, 6, 8, 10);
            return card;
        }

        // What's playing (Spotify, YouTube in a browser…) with previous / play-pause / next; hidden when nothing is
        // What's playing (Media.cs): title, artist, previous / play-pause / next; hidden when nothing plays
        class NowPlaying
        {
            public readonly Border Card;

            public NowPlaying()
            {
                var buttons = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                buttons.Children.Add(Button("", Media.Previous));
                Border pb = Button(Media.Playing ? "" : "", () => { Media.Toggle(); });
                buttons.Children.Add(pb);
                buttons.Children.Add(Button("", Media.Next));
                DockPanel.SetDock(buttons, System.Windows.Controls.Dock.Right);
                var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 0, 0) };
                text.Children.Add(Dropdown.Text(Media.Title ?? "", 13, Theme.Primary, true));
                text.Children.Add(Dropdown.Text(Media.Artist ?? "", 12, Theme.Secondary, false));
                var dp = new DockPanel();
                dp.Children.Add(buttons);
                dp.Children.Add(text);
                Card = Dropdown.Card(dp);
                Card.Visibility = Media.Has ? Visibility.Visible : Visibility.Collapsed;
                // (the play button shows the new state at once; Windows confirms a moment later)
                pb.AddHandler(UIElement.MouseLeftButtonUpEvent, new MouseButtonEventHandler((s, e) => { var t = (TextBlock)pb.Child; t.Text = t.Text == "" ? "" : ""; }), true); // (handled by the button: still flips)
            }

            static Border Button(string glyph, Action run)
            {
                var b = Theme.Hover(new Border { Width = 32, Height = 30, CornerRadius = new CornerRadius(8), Child = Dropdown.Glyph(glyph, 14, Theme.Primary), Cursor = Cursors.Hand }, Brushes.Transparent);
                b.MouseLeftButtonUp += (s, e) => { try { run(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
                return b;
            }
        }
    }
}
