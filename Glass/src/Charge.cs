// Charging details for the battery menu and the menu bar's charging pill: the charge limit (G-Helper's, 80%),
// time until the battery reaches it, and "Charging on hold" once it's there.
using System;
using System.Collections.Generic;
using System.IO;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace Glass
{
    public static class Charge
    {
        // G-Helper's charge limit (its config's charge_limit), 100 if none
        public static int Limit()
        {
            if ((DateTime.UtcNow - limitRead).TotalSeconds < 20) return limit; // (the charging card asks 10 times a second)
            int v = GHelper("charge_limit");
            bool had = limitRead != default(DateTime);
            limitRead = DateTime.UtcNow;
            if (v == -1 && had) return limit; // (unreadable now, G-Helper may be rewriting it: the last value, not "no limit")
            limit = v >= 40 && v <= 100 ? v : 100;
            return limit;
        }

        static int limit = 100;
        static DateTime limitRead;

        // A number from G-Helper's config.json (only read, never written), or -1 (G-Helper may be rewriting it: ask again later)
        public static int GHelper(string key)
        {
            try
            {
                return ConfigNumber(ReadConfig(), key);
            }
            catch { return -1; }
        }

        static string ReadConfig()
        {
            string path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"GHelper\config.json");
            return File.ReadAllText(path);
        }

        static int ConfigNumber(string snapshot, string key)
        {
            Match m = Regex.Match(snapshot, "\"" + key + "\"\\s*:\\s*(\\d+)");
            int v;
            return m.Success && int.TryParse(m.Groups[1].Value, out v) ? v : -1;
        }

        static int SnapshotNumber(Dictionary<string, object> config, string key)
        {
            object value;
            return config != null && config.TryGetValue(key, out value) && value is int && (int)value >= 0 ? (int)value : -1;
        }

        static bool ParsePowerSnapshot(string snapshot, out int mode, out int gpu)
        {
            mode = gpu = -1;
            try
            {
                var config = new JavaScriptSerializer().DeserializeObject(snapshot) as Dictionary<string, object>;
                mode = SnapshotNumber(config, "performance_mode");
                gpu = SnapshotNumber(config, "gpu_mode");
                return mode >= 0;
            }
            catch (ArgumentException) { return false; }
            catch (InvalidOperationException) { return false; }
        }

        internal static bool PowerSnapshot(out int mode, out int gpu)
        {
            mode = gpu = -1;
            try { return ParsePowerSnapshot(ReadConfig(), out mode, out gpu); }
            catch (IOException) { return false; }
            catch (UnauthorizedAccessException) { return false; }
        }

        static bool GamingConfig(string snapshot)
        {
            int mode, gpu;
            return ParsePowerSnapshot(snapshot, out mode, out gpu) && mode == 0 && (gpu == 1 || gpu == 2);
        }

        public static bool GamingReady()
        {
            int mode, gpu;
            return PowerSnapshot(out mode, out gpu) && mode == 0 && (gpu == 1 || gpu == 2);
        }

        public static string GamingSnapshotCheck()
        {
            bool ok = GamingConfig("{\"performance_mode\":0,\"gpu_mode\":1}") && GamingConfig("{\"performance_mode\":0,\"gpu_mode\":2}") &&
                !GamingConfig("{\"performance_mode\":0,\"gpu_mode\":0}") &&
                !GamingConfig("{\"performance_mode\":2,\"gpu_mode\":1}") &&
                !GamingConfig("{\"performance_mode\":0}") &&
                !GamingConfig("{\"performance_mode\":0,\"gpu_mode\":1,\"partial\":{") &&
                !GamingConfig("{\"nested\":{\"performance_mode\":0,\"gpu_mode\":1}}");
            return (ok ? "PASS" : "FAIL") + " Gaming mode requires both values in one G-Helper snapshot";
        }

        // Time until the battery reaches the limit at the current charge rate; null when not charging or unknown
        static TimeSpan? toLimit;
        static int toLimitFor = -1;
        static DateTime toLimitRead;
        public static TimeSpan? ToLimit(int limit)
        {
            // (a WinRT battery report: the charging card asked 10 times a second on the UI thread, during its morph too)
            if (limit == toLimitFor && (DateTime.UtcNow - toLimitRead).TotalSeconds < 20) return toLimit;
            toLimitFor = limit; toLimitRead = DateTime.UtcNow;
            return toLimit = ReadToLimit(limit);
        }

        static TimeSpan? ReadToLimit(int limit)
        {
            try
            {
                var r = global::Windows.Devices.Power.Battery.AggregateBattery.GetReport();
                if (r.ChargeRateInMilliwatts == null || r.RemainingCapacityInMilliwattHours == null || r.FullChargeCapacityInMilliwattHours == null) return null;
                return Estimate(r.RemainingCapacityInMilliwattHours.Value, r.FullChargeCapacityInMilliwattHours.Value, r.ChargeRateInMilliwatts.Value, limit);
            }
            catch { return null; }
        }

        public static TimeSpan? Estimate(int remainingMwh, int fullMwh, int rateMw, int limit)
        {
            double left = fullMwh * limit / 100.0 - remainingMwh;
            if (rateMw < 300 || left <= 0) return null; // trickle or done: no honest estimate
            return TimeSpan.FromHours(left / rateMw);
        }

        public static string Status(int pct, bool charging)
        {
            int limit = Limit();
            if (!charging) return pct < limit - 2 ? "Plugged in, not charging" : limit >= 100 ? "Fully charged" : "Charging on hold at the " + limit + "% limit";
            TimeSpan? t = ToLimit(limit);
            return t == null ? "Charging" : "Charging · " + Short(t.Value) + " to " + limit + "%";
        }

        public static string Short(TimeSpan t) { return t.TotalMinutes < 60 ? Math.Max(1, (int)t.TotalMinutes) + " min" : (int)t.TotalHours + " h " + t.Minutes + " min"; }

        // --shot self-check for Estimate
        public static string Check()
        {
            TimeSpan? a = Estimate(40000, 56000, 20000, 80), b = Estimate(45000, 56000, 20000, 80), c = Estimate(40000, 56000, 100, 80);
            bool ok = a != null && Math.Abs(a.Value.TotalMinutes - 14.4) < 0.1 && b == null && c == null;
            return (ok ? "PASS" : "FAIL") + " charging time check";
        }
    }
}
