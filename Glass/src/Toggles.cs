// The Control Center's switches that Windows doesn't give apps a simple on/off for: Airplane mode, Mobile hotspot,
// Night light, Energy saver, Nearby sharing, Keep awake, Live Captions, Camera access. Each reads the real state and changes the real setting.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using Microsoft.Win32;
using Windows.Devices.Radios;
using Windows.Networking.Connectivity;
using Windows.Networking.NetworkOperators;

namespace Glass
{
    public static class Toggles
    {
        // ---- Airplane mode: every radio off; turning it off again brings back the ones that were on

        public static bool Airplane { get { return Radios.All.Count > 0 && Radios.All.All(r => !Radios.On(r)); } }

        public static void FlipAirplane()
        {
            if (!Airplane)
            {
                var on = Radios.All.Where(Radios.On).ToList();
                Settings.Set("airplane_restore", string.Join("|", on.Select(r => r.Kind.ToString())));
                foreach (Radio r in on) r.SetStateAsync(RadioState.Off);
            }
            else
            {
                string[] kinds = Settings.Get("airplane_restore", "WiFi|Bluetooth").Split('|');
                foreach (Radio r in Radios.All.Where(r => kinds.Contains(r.Kind.ToString()))) r.SetStateAsync(RadioState.On);
            }
        }

        // ---- Mobile hotspot: shares the current internet connection over Wi-Fi

        static NetworkOperatorTetheringManager Hotspot()
        {
            try
            {
                ConnectionProfile p = NetworkInformation.GetInternetConnectionProfile();
                return p != null ? NetworkOperatorTetheringManager.CreateFromConnectionProfile(p) : null;
            }
            catch (Exception e) { Log.Write(e); return null; }
        }

        public static bool HotspotOn { get { var m = Hotspot(); return m != null && m.TetheringOperationalState == TetheringOperationalState.On; } }

        public static void FlipHotspot(Action done)
        {
            var m = Hotspot();
            if (m == null) return;
            var op = m.TetheringOperationalState == TetheringOperationalState.On ? m.StopTetheringAsync() : m.StartTetheringAsync();
            WinRt.Then(op, r => { if (r.Status != TetheringOperationStatus.Success) Log.Write("hotspot: " + r.Status + " " + r.AdditionalErrorMessage); done(); });
        }

        // ---- Night light: Windows keeps its state in a small binary value (format from nightlight-cli, MIT).
        // shortcut: undocumented format; if a Windows update changes it, the switch does nothing and Settings still works

        const string NightKey = @"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

        static byte[] NightData()
        {
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(NightKey)) return k != null ? k.GetValue("Data") as byte[] : null;
        }

        public static bool NightLight { get { byte[] d = NightData(); return d != null && d.Length > 18 && d[18] == 0x15; } }

        public static void FlipNightLight()
        {
            byte[] d = NightData();
            byte[] n = d != null ? NightFlipped(d) : null;
            if (n == null) return;
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(NightKey, true)) k.SetValue("Data", n, RegistryValueKind.Binary);
        }

        // --shot self-check on the real value, without writing it: flipping twice gives the same bytes back
        // (apart from the change counter at 10-14)
        public static string NightCheck()
        {
            byte[] d = NightData();
            if (d == null) return "SKIP night light check: no saved state";
            byte[] once = NightFlipped(d), twice = once != null ? NightFlipped(once) : null;
            bool ok = twice != null && twice.Length == d.Length && once[18] != d[18] && Enumerable.Range(0, d.Length).All(i => (i >= 10 && i < 15) || twice[i] == d[i]);
            return (ok ? "PASS" : "FAIL") + " night light check: on/off bytes round-trip (" + d.Length + " bytes)";
        }

        static byte[] NightFlipped(byte[] d)
        {
            byte[] n;
            if (d.Length == 43 && d[18] == 0x15) // on -> off: drop the 2 bytes at 23-24
            {
                n = new byte[41];
                Array.Copy(d, 0, n, 0, 22);
                Array.Copy(d, 25, n, 23, 18);
                n[18] = 0x13;
            }
            else if (d.Length == 41 && d[18] == 0x13) // off -> on: insert 0x10 0x00 at 23
            {
                n = new byte[43];
                Array.Copy(d, 0, n, 0, 22);
                Array.Copy(d, 23, n, 25, 18);
                n[18] = 0x15;
                n[23] = 0x10;
                n[24] = 0x00;
            }
            else { Log.Write("night light: unknown format, " + d.Length + " bytes"); return null; }
            for (int i = 10; i < 15; i++) if (n[i] != 0xff) { n[i]++; break; } // change counter Windows watches
            return n;
        }

        // ---- Energy saver: Windows turns it on below a battery level; 100% = always on (on battery). Off puts the
        // old level back. Plugged in, Windows doesn't use it.

        [StructLayout(LayoutKind.Sequential)] struct PowerStatus { public byte AC, Flag, Percent, SystemStatus; public int Life, Full; }
        [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out PowerStatus s);

        public static bool EnergySaver { get { PowerStatus s; return GetSystemPowerStatus(out s) && s.SystemStatus == 1; } }
        public static bool Plugged { get { PowerStatus s; return GetSystemPowerStatus(out s) && s.AC == 1; } }

        public static bool EnergySaverWanted { get { return Settings.Get("saver_restore", "") != ""; } }

        // The switch follows what it shows (on = running or switched on here):
        //  - switched on here           -> off: Windows' own low-battery level comes back
        //  - on by Windows (low battery) -> off now; its level comes back once you plug in (ResumeAutoSaver)
        //  - off                         -> on: level 100% = always on while on battery
        // What a click does, from (switched on here, running now): restore / pause / force
        public static string SaverPlan(bool wanted, bool running) { return wanted ? "restore" : running ? "pause" : "force"; }

        // --shot self-check of the decision only (no power setting is touched)
        public static string SaverCheck()
        {
            bool ok = SaverPlan(true, true) == "restore" && SaverPlan(true, false) == "restore" && SaverPlan(false, true) == "pause" && SaverPlan(false, false) == "force";
            return (ok ? "PASS" : "FAIL") + " energy saver check: switched-on-here turns off, on-by-Windows pauses, off turns on";
        }

        // powercfg runs off the UI thread (2-3 runs froze the bar and dock); the state is saved only when Windows took the change.
        // done: on the UI thread once finished
        static bool saverBusy;
        public static void FlipEnergySaver(Action done)
        {
            if (saverBusy) return;
            saverBusy = true;
            string plan = SaverPlan(EnergySaverWanted, EnergySaver), restore = Settings.Get("saver_restore", "20"), paused = Settings.Get("saver_paused", "");
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    if (plan == "restore") { if (SetThreshold(restore)) Settings.Set("saver_restore", ""); }
                    else if (plan == "pause") { string now = Threshold(); if (SetThreshold("0")) Settings.Set("saver_paused", now); }
                    else
                    {
                        string old = paused != "" ? paused : Threshold();
                        if (SetThreshold("100")) { Settings.Set("saver_restore", old); Settings.Set("saver_paused", ""); }
                    }
                }
                catch (Exception e) { Log.Write(e); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { saverBusy = false; if (done != null) done(); }));
            });
        }

        // Plugged in after Energy Saver was switched off at low battery: Windows' own level is put back
        // Not in a game (powercfg re-applies the power plan); off the UI thread; a failure is tried again 10 min later
        public static void ResumeAutoSaver()
        {
            string paused = Settings.Get("saver_paused", "");
            if (paused == "" || !Plugged || Glass.Focus.GameHold() != null || DateTime.UtcNow - resumeTried < TimeSpan.FromMinutes(10)) return;
            resumeTried = DateTime.UtcNow;
            System.Threading.ThreadPool.QueueUserWorkItem(_ => { if (SetThreshold(paused)) { Settings.Set("saver_paused", ""); resumeTried = DateTime.MinValue; } });
        }
        static DateTime resumeTried = DateTime.MinValue;

        static string Threshold()
        {
            Match m = Regex.Match(PowerCfg("/q SCHEME_CURRENT SUB_ENERGYSAVER ESBATTTHRESHOLD") ?? "", @"Current DC Power Setting Index:\s*0x([0-9a-fA-F]+)");
            return m.Success ? Convert.ToInt32(m.Groups[1].Value, 16).ToString() : "20"; // 20% = Windows' default
        }

        static bool SetThreshold(string percent)
        {
            return PowerCfg("/setdcvalueindex SCHEME_CURRENT SUB_ENERGYSAVER ESBATTTHRESHOLD " + percent) != null &&
                PowerCfg("/setactive SCHEME_CURRENT") != null;
        }

        static string PowerCfg(string args)
        {
            Tuple<bool, string> r = NetTools.Run("powercfg.exe", args);
            return r.Item1 ? r.Item2 : null; // null: it failed
        }

        // ---- Keep awake: 0 off, 1 for an hour, 2 while plugged in, 3 until switched off. The request belongs to the thread
        // that makes it, so it's made on the UI thread (alive as long as Glass); never saved, so after a restart the
        // laptop can always sleep again.

        [DllImport("kernel32.dll")] static extern uint SetThreadExecutionState(uint flags);
        public static int Awake { get; private set; }
        static DateTime awakeUntil;
        static System.Windows.Threading.DispatcherTimer awakeTimer;

        public static void SetAwake(int mode)
        {
            if (mode == 2 && !Plugged) mode = 0; // (unplugged: "while plugged in" is already over)
            Awake = mode;
            awakeUntil = DateTime.UtcNow.AddHours(1);
            SetThreadExecutionState(mode == 0 ? 0x80000000u : 0x80000003u); // ES_CONTINUOUS alone clears; | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED holds
            if (awakeTimer == null)
            {
                awakeTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(20) };
                awakeTimer.Tick += (s, e) => { if ((Awake == 1 && DateTime.UtcNow >= awakeUntil) || (Awake == 2 && !Plugged)) SetAwake(0); };
            }
            awakeTimer.IsEnabled = mode == 1 || mode == 2;
        }

        // ---- Nearby sharing (send files to nearby PCs): off, or with your devices only
        // shortcut: Windows reads this when sharing starts; if Settings still shows the old state, it catches up on its own

        const string CdpKey = @"Software\Microsoft\Windows\CurrentVersion\CDP";

        public static bool NearbyShare
        {
            get { using (RegistryKey k = Registry.CurrentUser.OpenSubKey(CdpKey)) return k != null && Convert.ToInt32(k.GetValue("NearShareChannelUserAuthzPolicy", 0)) != 0; }
        }

        public static void FlipNearbyShare()
        {
            using (RegistryKey k = Registry.CurrentUser.CreateSubKey(CdpKey))
            {
                bool on = Convert.ToInt32(k.GetValue("NearShareChannelUserAuthzPolicy", 0)) != 0;
                k.SetValue("NearShareChannelUserAuthzPolicy", on ? 0 : 1, RegistryValueKind.DWord);
                if (!on) k.SetValue("CdpSessionUserAuthzPolicy", 1, RegistryValueKind.DWord);
            }
        }

        // ---- Live Captions: on while its window runs; Win+Ctrl+L starts or closes it (Windows' own shortcut)

        public static bool Captions
        {
            get { var p = Process.GetProcessesByName("LiveCaptions"); foreach (var x in p) x.Dispose(); return p.Length > 0; }
        }

        public static void FlipCaptions() { MenuBar.Keys(0x5B, 0x11, 0x4C); }

        // ---- Camera access (Settings > Privacy > Camera "Camera access"): the machine-wide switch, so no app can use it.
        // Glass runs as admin, which that switch needs; Windows applies it at once (an app filming now loses the picture)

        const string CamKey = @"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";

        public static bool CameraAllowed
        {
            get { try { using (RegistryKey k = Registry.LocalMachine.OpenSubKey(CamKey)) return k == null || (k.GetValue("Value") as string) != "Deny"; } catch { return true; } }
        }

        public static void FlipCamera()
        {
            bool allow = !CameraAllowed;
            using (RegistryKey k = Registry.LocalMachine.CreateSubKey(CamKey)) k.SetValue("Value", allow ? "Allow" : "Deny", RegistryValueKind.String);
            Log.Write("camera access: " + (allow ? "allowed" : "blocked"));
        }
    }
}
