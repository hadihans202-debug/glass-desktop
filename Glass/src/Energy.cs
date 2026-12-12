// The Battery menu's "Energy Use · Last Hour" (macOS's "Using Significant Energy"): the apps that used the most energy,
// from Windows' own energy log (SRUM). powercfg is the only reader that needs no extra library, but it takes ~8 s and
// writes ~13 MB, so it runs off the UI thread, only when the Battery menu opens, at most every 5 minutes.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Controls;

namespace Glass
{
    public static class Energy
    {
        public class Use { public string Id, Exe, Family; public long Energy; public double Share; } // Exe: desktop apps; Family: Store apps

        static List<Use> top; // null until the first read finishes
        static DateTime at = DateTime.MinValue;
        static bool busy;

        // The cached list; a stale one is read again in the background and ready() runs on the UI thread when it's in
        public static List<Use> Top(Action ready)
        {
            if (!busy && (DateTime.UtcNow - at).TotalMinutes >= 5)
            {
                busy = true;
                var ui = System.Windows.Threading.Dispatcher.CurrentDispatcher;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    List<Use> fresh = Read();
                    ui.BeginInvoke(new Action(() => { top = fresh ?? top ?? new List<Use>(); at = DateTime.UtcNow; busy = false; ready(); }));
                });
            }
            return top;
        }

        static List<Use> Read()
        {
            string csv = Path.Combine(Path.GetTempPath(), "glass-srum-" + Guid.NewGuid().ToString("N") + ".csv"); // (a fixed name in a folder other programs can write to)
            try
            {
                using (var p = Process.Start(new ProcessStartInfo("powercfg.exe", "/srumutil /output \"" + csv + "\" /csv") { UseShellExecute = false, CreateNoWindow = true }))
                    if (!p.WaitForExit(60000)) { try { p.Kill(); } catch { } return null; } // (hung: the menu doesn't wait forever)
                return Load(csv);
            }
            catch (Exception e) { Log.Write(e); return null; }
            finally { try { File.Delete(csv); } catch { } }
        }

        public static List<Use> Load(string csv) { return Parse(File.ReadLines(csv), DateTime.UtcNow, DosPaths()); }

        // Energy per app over the hour before now (SRUM stamps are UTC; recent rows come every few minutes, older ones
        // hourly, so "last hour" is roughly that). Share = of everything the log counted, Windows' own processes included.
        public static List<Use> Parse(IEnumerable<string> lines, DateTime nowUtc, Func<string, string> dosPath)
        {
            string from = nowUtc.AddHours(-1).ToString("yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture);
            var sum = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
            long total = 0;
            int cols = 0;
            foreach (string line in lines)
            {
                string[] f = line.Split(',');
                if (cols == 0) { cols = f.Length; continue; } // the header (26 columns on this Windows build; others differ)
                if (f.Length < cols) continue;
                int n = f.Length - (cols - 1); // a path can hold commas: the columns after AppId are fixed
                string id = string.Join(",", f, 0, n).Trim();
                long e;
                if (string.CompareOrdinal(f[n + 1].Trim(), from) < 0 || !long.TryParse(f[f.Length - 1].Trim(), out e) || id.StartsWith("EMI_")) continue; // EMI_: the chip's own meters, not apps
                total += e;
                long s; sum.TryGetValue(id, out s); sum[id] = s + e;
            }
            string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows) + "\\";
            var list = new List<Use>();
            foreach (var kv in sum.OrderByDescending(kv => kv.Value))
            {
                var u = new Use { Id = kv.Key, Energy = kv.Value, Share = total > 0 ? (double)kv.Value / total : 0 };
                string[] pkg = kv.Key.Split('_'); // Store apps: Name_Version_Arch_Resource_PublisherId
                if (kv.Key.StartsWith("\\Device\\")) u.Exe = dosPath(kv.Key);
                else if (pkg.Length == 5 && pkg[4].Length == 13) u.Family = pkg[0] + "_" + pkg[4];
                if ((u.Exe == null && u.Family == null) || (u.Exe != null && u.Exe.StartsWith(windows, StringComparison.OrdinalIgnoreCase))) continue; // Windows itself
                list.Add(u);
                if (list.Count == 15) break;
            }
            return list;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int QueryDosDevice(string name, StringBuilder target, int max);

        // \Device\HarddiskVolume3\x -> C:\x
        static Func<string, string> DosPaths()
        {
            var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string drive in Environment.GetLogicalDrives())
            {
                var sb = new StringBuilder(260);
                if (QueryDosDevice(drive.Substring(0, 2), sb, 260) > 0) map[sb.ToString()] = drive.Substring(0, 2);
            }
            return p => { int i = p.IndexOf('\\', 8); string l; return i > 0 && map.TryGetValue(p.Substring(0, i), out l) ? l + p.Substring(i) : null; };
        }

        public static string Check()
        {
            var lines = new[]
            {
                "AppId, UserId, TimeStamp, OnBattery, ScreenOn, BatterySaverActive, LowPowerEpochActive, Foreground, InteractivityState, Container, Committed, TimeInMSec, MeasuredBitmap, EnergyLoss, CPUEnergyConsumption, GpuEnergyConsumption, DisplayEnergyConsumption, DiskEnergyConsumption, NetworkEnergyConsumption, MBBEnergyConsumption, NPUEnergyConsumption, OtherEnergyConsumption, EmiEnergyConsumption, CPUEnergyConsumptionWorkOnBehalf, CPUEnergyConsumptionAttributed, TotalEnergyConsumption",
                "\\Device\\V1\\Apps\\A, Inc\\a.exe, S, 2026-12-05T12:30:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 300",
                "\\Device\\V1\\Apps\\A, Inc\\a.exe, S, 2026-12-05T12:50:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 300",
                "Claude_1.0.0.0_x64__pzs8sxrjxfjjc, S, 2026-12-05T12:50:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 200",
                "\\Device\\V1\\Old.exe, S, 2026-12-05T10:00:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9999",
                "EMI_Socket Power, S, 2026-12-05T12:50:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9999",
                "System, S, 2026-12-05T12:50:00.0000, FALSE, TRUE, FALSE, FALSE, TRUE, x, FALSE, TRUE, 1, b0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 200",
            };
            List<Use> l = Parse(lines, new DateTime(2026, 12, 5, 13, 0, 0, DateTimeKind.Utc), p => p.Replace("\\Device\\V1", "D:"));
            bool ok = l.Count == 2 && l[0].Exe == "D:\\Apps\\A, Inc\\a.exe" && l[0].Energy == 600 && Math.Abs(l[0].Share - 0.6) < 1e-9 && l[1].Family == "Claude_pzs8sxrjxfjjc";
            return (ok ? "PASS" : "FAIL") + " energy check: SRUM rows of the last hour summed per app, meters and Windows left out";
        }

        // ---------------------------------------------------------- the Battery menu's section

        public static void AddTo(Dropdown d)
        {
            int asked = d.Opening;
            List<Use> uses = Top(() => { if (d.Still(asked)) d.Rebuild(); }); // (a reused menu window may show another menu by then)
            d.Add(Dropdown.Section("Energy Use · Last Hour"));
            if (uses == null) { d.Add(Dropdown.Info("Checking energy use…")); return; }
            List<AppWindow> open = Glass.Windows.List();
            int shown = 0;
            foreach (Use u in uses)
            {
                Func<string, bool> mine = aumid => aumid != null && u.Family != null && aumid.StartsWith(u.Family + "!", StringComparison.OrdinalIgnoreCase);
                AppEntry a = Catalog.Apps.FirstOrDefault(x => u.Exe != null ? x.Matches(u.Exe, null) : mine(x.Aumid));
                AppWindow w = open.FirstOrDefault(x => u.Exe != null ? string.Equals(x.Exe, u.Exe, StringComparison.OrdinalIgnoreCase) : mine(x.Aumid));
                if (a == null && (w == null || u.Exe == null)) continue; // apps only: in Start or with a window (not services like Defender)
                string name = a != null ? a.Name : Describe(u.Exe);
                var row = Dropdown.Row(null, name, Math.Max(1, (int)Math.Round(u.Share * 100)) + "%", false, w == null ? (Action)null : () => { Dropdown.CloseAll(); Glass.Windows.Activate(w.Handle); });
                var img = new Image { Source = a != null ? Icons.Get(a.Parsing, (int)(20 * App.SystemDpi)) : Icons.Get(u.Exe, (int)(20 * App.SystemDpi)), Width = 20, Height = 20, Margin = new Thickness(3, 0, 13, 0) };
                DockPanel.SetDock(img, System.Windows.Controls.Dock.Left);
                ((DockPanel)row.Child).Children.Insert(0, img);
                d.Add(row);
                if (++shown == 5) break;
            }
            if (shown == 0) d.Add(Dropdown.Info("No apps used much energy"));
        }

        static string Describe(string exe)
        {
            try { string s = FileVersionInfo.GetVersionInfo(exe).FileDescription; if (!string.IsNullOrWhiteSpace(s)) return s.Trim(); } catch { }
            return Path.GetFileNameWithoutExtension(exe);
        }
    }
}
