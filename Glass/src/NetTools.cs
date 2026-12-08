// Wi-Fi menu extras: live speed of the connection in use, its link details (signal, band, rate, IP) and the
// network tools (Flush DNS, Renew IP, Reset Winsock). Glass runs elevated, so ipconfig/netsh need no prompt.
using System;
using System.Diagnostics;
using System.Linq;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Text.RegularExpressions;

namespace Glass
{
    public static class NetTools
    {
        // The interface carrying traffic: up, not loopback/tunnel, has a default gateway; the busiest wins (Wi-Fi + cable)
        public static NetworkInterface Active()
        {
            try
            {
                return NetworkInterface.GetAllNetworkInterfaces()
                    .Where(n => n.OperationalStatus == OperationalStatus.Up && n.NetworkInterfaceType != NetworkInterfaceType.Loopback && n.NetworkInterfaceType != NetworkInterfaceType.Tunnel
                        && n.GetIPProperties().GatewayAddresses.Any(g => !g.Address.Equals(System.Net.IPAddress.Any) && !g.Address.Equals(System.Net.IPAddress.IPv6Any)))
                    .OrderByDescending(n => n.GetIPStatistics().BytesReceived).FirstOrDefault();
            }
            catch (Exception e) { Log.Write(e); return null; }
        }

        // The Wi-Fi adapter's connection name ("Wi-Fi"), for ipconfig /release <name>
        public static NetworkInterface WiFi()
        {
            try { return NetworkInterface.GetAllNetworkInterfaces().FirstOrDefault(n => n.NetworkInterfaceType == NetworkInterfaceType.Wireless80211 && n.OperationalStatus == OperationalStatus.Up); }
            catch { return null; }
        }

        // Total bytes so far (the menu shows the difference each second); false when the interface went away
        public static bool Bytes(NetworkInterface n, out long rx, out long tx)
        {
            rx = tx = 0;
            try { IPInterfaceStatistics s = n.GetIPStatistics(); rx = s.BytesReceived; tx = s.BytesSent; return true; }
            catch { return false; }
        }

        public static string Rate(double bytesPerSecond)
        {
            if (bytesPerSecond >= 1e6) return (bytesPerSecond / 1e6).ToString(bytesPerSecond >= 1e8 ? "0" : "0.0") + " MB/s";
            return Math.Round(bytesPerSecond / 1e3) + " KB/s";
        }

        public static string Ip(NetworkInterface n)
        {
            try { return n.GetIPProperties().UnicastAddresses.Where(a => a.Address.AddressFamily == AddressFamily.InterNetwork).Select(a => a.Address.ToString()).FirstOrDefault(); }
            catch { return null; }
        }

        // "90% · 5 GHz ch 161 · 867 Mbps · 192.168.1.5" from netsh (English Windows wording, like the saved-profile list); slow, call off the UI thread
        public static string Details(NetworkInterface n)
        {
            string o = Run("netsh.exe", "wlan show interfaces").Item2;
            Func<string, string> field = k => { Match m = Regex.Match(o, @"^\s*" + Regex.Escape(k) + @"\s*:\s*(.+?)\s*$", RegexOptions.Multiline); return m.Success ? m.Groups[1].Value : null; };
            string signal = field("Signal"), band = field("Band"), channel = field("Channel"), rate = field("Receive rate (Mbps)");
            double mbps;
            var parts = new System.Collections.Generic.List<string>();
            if (signal != null) parts.Add(signal);
            if (band != null || channel != null) parts.Add(((band ?? "") + (channel != null ? " ch " + channel : "")).Trim());
            if (rate != null && double.TryParse(rate, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out mbps)) parts.Add(Math.Round(mbps) + " Mbps");
            string ip = n != null ? Ip(n) : null;
            if (ip != null) parts.Add(ip);
            return string.Join(" · ", parts);
        }

        // ok = exit code 0; output for parsing. Blocks until the tool exits: call off the UI thread (also used by Toggles, StatusMenus)
        public static Tuple<bool, string> Run(string exe, string args)
        {
            try
            {
                using (var p = Process.Start(new ProcessStartInfo(exe, args) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true }))
                {
                    string output = p.StandardOutput.ReadToEnd(); // (returns when the tool exits: a renew without DHCP answer can take a minute)
                    bool done = p.WaitForExit(90000);
                    return Tuple.Create(done && p.ExitCode == 0, output);
                }
            }
            catch (Exception e) { Log.Write(e); return Tuple.Create(false, ""); }
        }

        // The tools; each returns the row's result text. Run off the UI thread.
        public static string FlushDns() { return Run("ipconfig.exe", "/flushdns").Item1 ? "Done ✓" : "Failed"; }

        // Only the Wi-Fi adapter (a cable or VPN keeps its address)
        public static string RenewIp()
        {
            NetworkInterface w = WiFi();
            if (w == null) return "No Wi-Fi connection";
            string name = "\"" + w.Name + "\"";
            Run("ipconfig.exe", "/release " + name); // (fails harmlessly on a static address; the renew is what counts)
            return Run("ipconfig.exe", "/renew " + name).Item1 ? "Done ✓" : "Failed";
        }

        public static string ResetWinsock() { return Run("netsh.exe", "winsock reset").Item1 ? "Restart to finish" : "Failed"; }
    }
}
