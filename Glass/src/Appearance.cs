// Appearance (Control Center): Dark, Light or Auto. Auto = light between sunrise and sunset at your weather city
// (worked out here, no internet), dark otherwise; with "Auto only when plugged in" (Glass Settings, on by default)
// it stays dark on battery. Windows' own app and system theme follow too. Drawback the user was told about: on the
// OLED, light lights far more pixels (more battery, more burn-in risk), hence the plugged-in option.
using System;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Glass
{
    public static class Appearance
    {
        public static string Mode { get { return Settings.Get("appearance", "dark"); } } // dark | light | auto
        public static bool OnBattery { get { return Settings.On("appearance_battery", false); } } // Auto also on battery
        const string Personalize = @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

        public static void Start()
        {
            Apply();
            // (Apply only acts on a change: a light Windows theme left from before a restart at night stayed light)
            if (Mode != "dark" && !Theme.Light && Glass.Focus.GameHold() == null && WindowsLight()) Windows(false);
            var t = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
            t.Tick += (s, e) => Apply();
            t.Start();
            SystemEvents.PowerModeChanged += (s, e) => App.Wpf.Dispatcher.BeginInvoke(new Action(Apply)); // plugged / unplugged
        }

        public static void Set(string mode) { Settings.Set("appearance", mode); Apply(); }
        public static void SetOnBattery(bool on) { Settings.Set("appearance_battery", on ? "1" : "0"); Apply(); }

        // Light right now?
        public static bool Wanted(string mode, DateTime now, DateTime rise, DateTime set, bool plugged, bool onBattery)
        {
            if (mode == "light") return true;
            if (mode != "auto") return false;
            return now >= rise && now < set && (plugged || onBattery);
        }

        static void Apply()
        {
            if (Glass.Focus.GameHold() != null) return; // (switching makes every window, the game too, redraw: the 1-minute check applies it after)
            double lat = Settings.Num("weather_lat", 51.48), lon = Settings.Num("weather_lon", 0.0); // (Greenwich until a city is set)
            DateTime rise, set;
            Sun(DateTime.Today, lat, lon, out rise, out set);
            bool plugged = System.Windows.Forms.SystemInformation.PowerStatus.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
            bool light = Wanted(Mode, DateTime.Now, rise, set, plugged, OnBattery);
            if (light == Theme.Light) return;
            Theme.SetLight(light);
            if (MenuBar.Current != null) MenuBar.Current.BuildTray(); // (one-colour tray icons take the new look's ink)
            GlassWindow.SetTint(GlassWindow.Tint); // every glass surface re-mixes its tint for the new look
            IconColors.Refresh(); // (the coloured icons' shades are picked per look: the yellow sun was 1.2:1 on the light bar)
            Windows(light);
        }

        // Either of Windows' two modes still light (so a dark start only writes and tells every app when it must)
        static bool WindowsLight()
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(Personalize))
                    return k != null && (Convert.ToInt32(k.GetValue("AppsUseLightTheme", 0)) != 0 || Convert.ToInt32(k.GetValue("SystemUsesLightTheme", 0)) != 0);
            }
            catch { return true; }
        }

        // Windows' "app mode" and "Windows mode" (Settings > Personalization > Colors), then tell open apps
        static void Windows(bool light)
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(Personalize, true))
                {
                    if (k == null) return;
                    if (Settings.Get("orig_apps_light", null) == null) // remembered once, for undoing by hand
                    {
                        Settings.Set("orig_apps_light", Convert.ToString(k.GetValue("AppsUseLightTheme", 0)));
                        Settings.Set("orig_system_light", Convert.ToString(k.GetValue("SystemUsesLightTheme", 0)));
                    }
                    k.SetValue("AppsUseLightTheme", light ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("SystemUsesLightTheme", light ? 1 : 0, RegistryValueKind.DWord);
                }
                System.Threading.ThreadPool.QueueUserWorkItem(_ => { IntPtr result; Native.SendMessageTimeoutString(new IntPtr(0xFFFF), 0x1A, IntPtr.Zero, "ImmersiveColorSet", 2, 3000, out result); }); // WM_SETTINGCHANGE to all, SMTO_ABORTIFHUNG (off the UI thread)
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Sunrise and sunset (local time) for a day and place: the standard almanac formula, good to a few minutes
        public static void Sun(DateTime day, double lat, double lon, out DateTime rise, out DateTime set)
        {
            rise = day.Date.AddHours(Event(day, lat, lon, true));
            set = day.Date.AddHours(Event(day, lat, lon, false));
        }

        static double Event(DateTime day, double lat, double lon, bool rising)
        {
            const double rad = Math.PI / 180;
            double lngHour = lon / 15, t = day.DayOfYear + ((rising ? 6 : 18) - lngHour) / 24;
            double m = 0.9856 * t - 3.289;
            double l = Wrap(m + 1.916 * Math.Sin(m * rad) + 0.020 * Math.Sin(2 * m * rad) + 282.634, 360);
            double ra = Wrap(Math.Atan(0.91764 * Math.Tan(l * rad)) / rad, 360);
            ra = (ra + Math.Floor(l / 90) * 90 - Math.Floor(ra / 90) * 90) / 15;
            double sinDec = 0.39782 * Math.Sin(l * rad), cosDec = Math.Cos(Math.Asin(sinDec));
            double cosH = (Math.Cos(90.833 * rad) - sinDec * Math.Sin(lat * rad)) / (cosDec * Math.Cos(lat * rad));
            if (cosH > 1) return rising ? 24 : 0; // no sunrise (polar night): always dark
            if (cosH < -1) return rising ? 0 : 24; // no sunset (midnight sun): always light
            double h = (rising ? 360 - Math.Acos(cosH) / rad : Math.Acos(cosH) / rad) / 15;
            double ut = Wrap(h + ra - 0.06571 * t - 6.622 - lngHour, 24);
            return Wrap(ut + TimeZoneInfo.Local.GetUtcOffset(day).TotalHours, 24);
        }

        static double Wrap(double v, double max) { v %= max; return v < 0 ? v + max : v; }

        // --shot self-check: Greenwich on 3 Dec (sunrise ~07:50, sunset ~15:54 UTC, read in any time zone) and the Auto rule
        public static string Check()
        {
            DateTime day = new DateTime(2026, 12, 3), rise, set;
            Sun(day, 51.48, 0.0, out rise, out set);
            TimeSpan utc = TimeZoneInfo.Local.GetUtcOffset(day);
            Func<DateTime, double, double> off = (t, want) => { double d = Math.Abs((t - utc).TimeOfDay.TotalMinutes - want); return Math.Min(d, 1440 - d); }; // minutes from the UTC time
            bool sun = off(rise, 7 * 60 + 50) < 12 && off(set, 15 * 60 + 54) < 12;
            DateTime r = day.AddHours(8), s = day.AddHours(16), noon = day.AddHours(12), night = day.AddHours(21); // (the rule on its own: any time zone)
            bool rule = Wanted("auto", noon, r, s, true, false) && !Wanted("auto", noon, r, s, false, false) && Wanted("auto", noon, r, s, false, true)
                && !Wanted("auto", night, r, s, true, true) && Wanted("light", night, r, s, false, false) && !Wanted("dark", noon, r, s, true, true);
            return (sun && rule ? "PASS" : "FAIL") + " appearance check: sunrise " + rise.ToString("HH:mm") + ", sunset " + set.ToString("HH:mm") + ", Auto rules";
        }
    }
}
