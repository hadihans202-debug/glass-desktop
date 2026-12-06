// Data for the Now Bar's live activities: a call in progress, Explorer copying files, VPN / mobile hotspot, and
// connected Bluetooth headphones. Each reads off the UI thread, keeps cached state, and raises Changed on the UI
// thread only when what it shows changed.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Threading;
using Windows.Networking.Connectivity;
using Windows.Networking.NetworkOperators;

namespace Glass
{
    // ---------------------------------------------------------------- a voice / video call (an app using the mic)

    public static class Calls
    {
        public static event Action Changed;
        public static bool Active { get; private set; }
        public static string App { get; private set; }   // "Google Meet", "Discord"...
        public static string Exe { get; private set; }   // full path, for the icon
        public static string Aumid { get; private set; } // Store apps, for the icon
        public static DateTime Since { get; private set; } // UTC
        public static bool MicMuted { get; private set; } // the default communications mic

        static readonly string[][] Known =
        {
            new[] { "chrome|msedge|firefox|brave", "Browser" }, // (a browser using the mic counts as a call; Site() names it)
            new[] { "discord|discordptb|discordcanary", "Discord" },
            new[] { "whatsapp|whatsapp\\.root", "WhatsApp" },
            new[] { "ms-teams|teams", "Microsoft Teams" },
            new[] { "zoom|cpthost", "Zoom" },
            new[] { "slack", "Slack" },
            new[] { "skype|skypeapp", "Skype" },
            new[] { "telegram", "Telegram" },
            new[] { "phoneexperiencehost|yourphone", "Phone Link" },
        };

        static bool started, reading, again;
        static DateTime heard; // last time a call app had the mic

        public static void Start()
        {
            if (started) return;
            started = true;
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            t.Tick += (s, e) => Poll();
            t.Start();
            Volume.MicChanged += muted => Poll(); // the mute key: at once, not in 2 s
            Poll();
        }

        // The friendly name of a call app from its exe path, or null
        public static string Friendly(string exe)
        {
            if (string.IsNullOrEmpty(exe)) return null;
            string file = System.IO.Path.GetFileNameWithoutExtension(exe);
            foreach (string[] k in Known)
                if (Regex.IsMatch(file, "^(" + k[0] + ")$", RegexOptions.IgnoreCase)) return k[1];
            return null;
        }

        // A browser on a call: the service in one of its window titles (the open tab), else "Call"
        static readonly string[] Sites = { "Meet", "Zoom", "Teams", "Discord", "WhatsApp", "Slack", "Messenger", "Telegram", "Skype" };
        static string Site(string exe)
        {
            string found = null;
            Native.EnumWindows((h, l) =>
            {
                if (!Native.IsWindowVisible(h)) return true;
                string t = Native.Title(h);
                if (t.Length == 0) return true;
                int pid; Native.GetWindowThreadProcessId(h, out pid);
                if (!string.Equals(Native.ProcessPath(pid), exe, StringComparison.OrdinalIgnoreCase)) return true;
                foreach (string s in Sites)
                    if (Regex.IsMatch(t, "\\b" + s + "\\b")) { found = s == "Meet" ? "Google Meet" : s == "Teams" ? "Microsoft Teams" : s; return false; }
                return true;
            }, IntPtr.Zero);
            return found ?? "Call";
        }

        static void Poll()
        {
            if (reading) { again = true; return; }
            reading = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var found = new List<Tuple<string, string, string>>(); // name, exe, aumid
                bool? muted = null;
                try
                {
                    foreach (int pid in Volume.LiveCapturePids())
                    {
                        string path = Native.ProcessPath(pid), name = Friendly(path);
                        if (name == "Browser") name = Site(path);
                        if (name != null && !found.Any(f => f.Item2 == path)) found.Add(Tuple.Create(name, path, Native.ProcessAumid(pid)));
                    }
                    if (found.Count > 0) muted = Volume.LiveMicMuted();
                }
                catch (Exception e) { Log.Write("calls: " + e.Message); }
                Glass.App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    reading = false;
                    if (again) { again = false; Poll(); }
                    Apply(found, muted);
                }));
            });
        }

        static void Apply(List<Tuple<string, string, string>> found, bool? muted)
        {
            DateTime now = DateTime.UtcNow;
            bool changed = false;
            if (found.Count > 0)
            {
                // the app already shown stays; a dedicated call app beats a browser
                var pick = found.FirstOrDefault(f => f.Item2 == Exe) ?? found.FirstOrDefault(f => !Regex.IsMatch(System.IO.Path.GetFileNameWithoutExtension(f.Item2) ?? "", "^(" + Known[0][0] + ")$", RegexOptions.IgnoreCase)) ?? found[0];
                heard = now;
                if (!Active) { Active = true; Since = now; changed = true; }
                if (pick.Item2 != Exe || pick.Item1 != App) { App = pick.Item1; Exe = pick.Item2; Aumid = pick.Item3; changed = true; }
            }
            else if (Active && now - heard >= TimeSpan.FromSeconds(5)) // (a brief mic drop keeps the call)
            {
                Active = false; App = Exe = Aumid = null; changed = true;
            }
            if (muted.HasValue && muted.Value != MicMuted) { MicMuted = muted.Value; changed = true; }
            if (changed && Changed != null) Changed();
        }

        public static void ToggleMute()
        {
            bool m = !MicMuted;
            Volume.LiveSetMicMute(m);
            MicMuted = m;
            if (Changed != null) Changed();
        }
    }

    public static partial class Volume
    {
        // Processes with a live capture session on any mic, muted mics included (a muted call is still a call).
        // Unlike Recording(): the privacy registry doesn't update on this Windows build, and that skips muted mics.
        internal static List<int> LiveCapturePids()
        {
            var pids = new List<int>();
            var en = NewEnumerator();
            IMMDeviceCollection all = null;
            try
            {
                en.EnumAudioEndpoints(1, 1, out all); // capture, DEVICE_STATE_ACTIVE
                int n;
                all.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IMMDevice d = null; IAudioSessionManager2 mgr = null; IAudioSessionEnumerator list = null;
                    try
                    {
                        all.Item(i, out d);
                        Guid iid = typeof(IAudioSessionManager2).GUID;
                        object o;
                        d.Activate(ref iid, 1, IntPtr.Zero, out o);
                        mgr = (IAudioSessionManager2)o;
                        mgr.GetSessionEnumerator(out list);
                        int m;
                        list.GetCount(out m);
                        for (int k = 0; k < m; k++)
                        {
                            object s = null;
                            try
                            {
                                list.GetSession(k, out s);
                                var c = (IAudioSessionControl2)s;
                                int state, pid;
                                c.GetState(out state);
                                if (state != 1) continue; // AudioSessionStateActive: recording now
                                c.GetProcessId(out pid);
                                if (pid > 0 && !pids.Contains(pid)) pids.Add(pid);
                            }
                            finally { if (s != null) Marshal.ReleaseComObject(s); }
                        }
                    }
                    catch (Exception e) { Log.Write("call mic sessions: " + e.Message); }
                    finally
                    {
                        if (list != null) Marshal.ReleaseComObject(list);
                        if (mgr != null) Marshal.ReleaseComObject(mgr);
                        if (d != null) Marshal.ReleaseComObject(d);
                    }
                }
            }
            finally
            {
                if (all != null) Marshal.ReleaseComObject(all);
                Marshal.ReleaseComObject(en);
            }
            return pids;
        }

        // The default communications mic (eCapture / eCommunications): the one call apps record from
        static IAudioEndpointVolume CallMic()
        {
            var en = NewEnumerator();
            IMMDevice d = null;
            try { return en.GetDefaultAudioEndpoint(1, 2, out d) == 0 && d != null ? EndpointVolume(d) : null; }
            finally { if (d != null) Marshal.ReleaseComObject(d); Marshal.ReleaseComObject(en); }
        }

        internal static bool? LiveMicMuted()
        {
            try
            {
                var v = CallMic();
                if (v == null) return null;
                try { bool m; return v.GetMute(out m) == 0 ? m : (bool?)null; } finally { Marshal.ReleaseComObject(v); }
            }
            catch { return null; }
        }

        internal static void LiveSetMicMute(bool mute)
        {
            try
            {
                var v = CallMic();
                if (v == null) return;
                try { Guid g = Guid.Empty; v.SetMute(mute, ref g); } finally { Marshal.ReleaseComObject(v); }
            }
            catch (Exception e) { Log.Write(e); }
        }
    }

    // ---------------------------------------------------------------- Explorer copying / moving / deleting files

    public static class Copies
    {
        public static event Action Changed;
        public static bool Active { get; private set; }
        public static int Percent { get; private set; } // -1 = unknown
        public static int Count { get; private set; }  // copy windows open
        static IntPtr window; // the least-done one, for Open()
        static bool started;

        public static void Start()
        {
            if (started) return;
            started = true;
            Percent = -1;
            // (FindWindowEx and another process's caption are cheap and never wait on Explorer: fine on the UI thread)
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            t.Tick += (s, e) => Scan();
            t.Start();
            Scan();
        }

        static void Scan()
        {
            int count = 0, pct = -1;
            IntPtr pick = IntPtr.Zero;
            for (IntPtr h = Native.FindWindowEx(IntPtr.Zero, IntPtr.Zero, "OperationStatusWindow", null); h != IntPtr.Zero;
                 h = Native.FindWindowEx(IntPtr.Zero, h, "OperationStatusWindow", null))
            {
                if (!Native.IsWindowVisible(h)) continue; // (Explorer makes it hidden and shows it only if the copy takes a while)
                count++;
                int p = ParsePercent(Native.Title(h));
                if (pick == IntPtr.Zero || (p >= 0 && (pct < 0 || p < pct))) { pick = h; pct = p; }
            }
            window = pick;
            if (count == Count && pct == Percent) return;
            Count = count; Percent = pct; Active = count > 0;
            if (Changed != null) Changed();
        }

        // "45% complete" -> 45; titles are localized ("7 % abgeschlossen", "%45 tamamlandı"), -1 if there's no percent
        public static int ParsePercent(string title)
        {
            if (string.IsNullOrEmpty(title)) return -1;
            Match m = Regex.Match(title, @"([0-9]{1,3})\s*%|%\s*([0-9]{1,3})");
            if (!m.Success) return -1;
            return Math.Min(100, int.Parse(m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value));
        }

        public static void Open() { if (window != IntPtr.Zero && Native.IsWindow(window)) Windows.Activate(window); }

        public static string Check()
        {
            bool ok = ParsePercent("45% complete") == 45 && ParsePercent("Zu 7 % abgeschlossen") == 7 && ParsePercent("%45 tamamlandı") == 45
                && ParsePercent("100% complete") == 100 && ParsePercent("2 items: 30% complete") == 30 && ParsePercent("Copying...") == -1 && ParsePercent(null) == -1;
            return (ok ? "PASS" : "FAIL") + " copy progress title parse";
        }
    }

    // ---------------------------------------------------------------- VPN and mobile hotspot

    public static class NetStatus
    {
        public static event Action Changed;
        public static string Vpn { get; private set; } // the connected VPN's name, or null
        public static bool Hotspot { get; private set; }
        public static int HotspotClients { get; private set; }
        static bool started, reading, again, told;
        static readonly Regex VpnLike = new Regex(@"wireguard|openvpn|tap-windows|wintun|nordlynx|protonvpn|anyconnect|fortinet|tailscale|zerotier|cloudflare warp|\bvpn\b", RegexOptions.IgnoreCase);

        public static void Start()
        {
            if (started) return;
            started = true;
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) }; // (hotspot clients joining change no address)
            t.Tick += (s, e) => Read();
            t.Start();
            NetworkChange.NetworkAddressChanged += (s, e) => App.Wpf.Dispatcher.BeginInvoke(new Action(Read)); // (raised on a worker thread)
            Read();
        }

        static void Read()
        {
            if (reading) { again = true; return; }
            reading = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                string vpn = null;
                bool hot = false;
                int clients = 0;
                try { vpn = FindVpn(); } catch (Exception e) { Log.Write("vpn: " + e.Message); }
                try
                {
                    ConnectionProfile p = NetworkInformation.GetInternetConnectionProfile();
                    var m = p != null ? NetworkOperatorTetheringManager.CreateFromConnectionProfile(p) : null;
                    hot = m != null && m.TetheringOperationalState == TetheringOperationalState.On;
                    clients = hot ? (int)m.ClientCount : 0;
                }
                catch (Exception e) { if (!told) { told = true; Log.Write("hotspot state: " + e.Message); } } // (once: it would repeat every 30 s)
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    reading = false;
                    if (again) { again = false; Read(); }
                    if (vpn == Vpn && hot == Hotspot && clients == HotspotClients) return;
                    Vpn = vpn; Hotspot = hot; HotspotClients = clients;
                    if (Changed != null) Changed();
                }));
            });
        }

        static string FindVpn()
        {
            foreach (NetworkInterface n in NetworkInterface.GetAllNetworkInterfaces())
            {
                if (n.OperationalStatus != OperationalStatus.Up) continue;
                bool ppp = n.NetworkInterfaceType == NetworkInterfaceType.Ppp; // Windows' own VPN connections
                if (!ppp && !VpnLike.IsMatch(n.Description + " " + n.Name)) continue;
                // a TAP adapter keeps a generic "Ethernet 3" name: its description says more
                return ppp || !Regex.IsMatch(n.Name, @"^(Ethernet|Local Area Connection)\b", RegexOptions.IgnoreCase) ? n.Name : n.Description;
            }
            return null;
        }
    }

    // ---------------------------------------------------------------- connected Bluetooth headphones / speakers

    public static class Earbuds
    {
        public static event Action Changed;
        public static string Name { get; private set; }
        public static int Level { get; private set; } // -1 = unknown
        public static bool Connected { get; private set; }
        public static bool Low { get { return Level >= 0 && Level <= 20; } }
        static DispatcherTimer poll, soon;
        static HashSet<Guid> audio; // containers of paired Bluetooth audio devices (worker thread)
        static bool started, reading, again, devices = true;

        public static void Start()
        {
            if (started) return;
            started = true;
            Level = -1;
            poll = new DispatcherTimer { Interval = TimeSpan.FromSeconds(60) }; // battery, only while one is connected
            poll.Tick += (s, e) => Read();
            // a connect comes in bursts and Windows reads the battery a moment later: wait for both
            soon = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
            soon.Tick += (s, e) => { soon.Stop(); Read(); };
            Bluetooth.Changed += () => { devices = true; soon.Stop(); soon.Start(); };
            Read();
        }

        static void Read()
        {
            if (reading) { again = true; return; }
            reading = true;
            bool fresh = devices;
            devices = false;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                string name = null;
                int level = -1;
                try
                {
                    if (fresh || audio == null) audio = new HashSet<Guid>(Volume.BtAudio().Select(b => b.Container));
                    var on = Bluetooth.Paired().Where(p => p.Item4 && audio.Contains(p.Item3)).ToList();
                    var levels = on.Count > 0 ? Bluetooth.Levels() : new List<KeyValuePair<string, int>>();
                    foreach (var p in on)
                    {
                        int l = levels.Where(x => Bluetooth.Same(x.Key, p.Item2)).Select(x => x.Value).DefaultIfEmpty(-1).First();
                        if (name == null || (level < 0 && l >= 0)) { name = p.Item2; level = l; } // the first with a known battery
                    }
                }
                catch (Exception e) { Log.Write("earbuds: " + e.Message); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    reading = false;
                    bool c = name != null;
                    if (c) { if (!poll.IsEnabled) poll.Start(); } else poll.Stop(); // (a connect wakes this through Bluetooth.Changed)
                    if (again) { again = false; Read(); }
                    if (c == Connected && name == Name && level == Level) return;
                    Connected = c; Name = name; Level = level;
                    if (Changed != null) Changed();
                }));
            });
        }
    }
}
