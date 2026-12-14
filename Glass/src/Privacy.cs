// Privacy dots in the menu bar (like macOS): orange while an app uses the microphone, green while one uses the camera.
// Windows records each app's use in the registry (ConsentStore: LastUsedTimeStop is 0 while in use); read every 2 s.
// Hover a dot for the apps.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using System.Windows.Input;
using Microsoft.Win32;

namespace Glass
{
    public static class Privacy
    {
        public static readonly StackPanel Dots = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 6, 0), Visibility = Visibility.Collapsed };
        static readonly Ellipse mic = Dot(Color.FromRgb(255, 159, 10)), cam = Dot(Color.FromRgb(48, 209, 88));
        static bool reading;

        static Ellipse Dot(Color c) { return new Ellipse { Width = 7, Height = 7, Margin = new Thickness(2, 0, 2, 0), Fill = new SolidColorBrush(c), Visibility = Visibility.Collapsed }; }

        public static void Start()
        {
            Action open = () => Open(Dots);
            Dots.Background = Brushes.Transparent;
            Dots.Cursor = Cursors.Hand;
            Dots.MouseLeftButtonUp += (s, e) => { e.Handled = true; open(); };
            Dropdown.KeyboardAction(Dots, "Microphone and camera activity", open);
            // each dot in its own little box, for its glow ring (or breathing) while in use: Settings > Animations
            foreach (Ellipse dot in new[] { cam, mic })
            {
                Ellipse d = dot;
                var box = new Grid { VerticalAlignment = VerticalAlignment.Center };
                box.Children.Add(d);
                Dots.Children.Add(box);
                // (one cycle, then 3 s with no clock running: the dot stays up the whole call)
                Action<bool> glow = Motion.Rested(Motion.Rings(box, d.Fill, "privacy", 7, 0.7, 1.8, 1300, 1, true), () => Motion.Ms("privacy", 1300), 3000),
                    breathe = Motion.Rested(Motion.Breathe(d, "privacy", 0.55, 1.4, 1400, true), () => Motion.Ms("privacy", 1400), 3000);
                Motion.Live("privacy", () => d.Visibility == Visibility.Visible && Dots.IsVisible && (MenuBar.Current == null || MenuBar.Current.Up),
                    on => { if (!on) { glow(false); breathe(false); } else if (Motion.Style("privacy") == 0) glow(true); else breathe(true); });
            }
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
            t.Tick += (s, e) => Check();
            t.Start();
            Volume.MicChanged += muted => Check(); // the mute key: at once, not in 2 s
            App.Wpf.Exit += (s, e) => CameraActivity.Stop();
            Check();
        }

        // The apps using the mic and the camera now (friendly names, for the Now Bar's dot; shown, never logged), and when that changes
        public static List<string> MicApps = new List<string>(), CamApps = new List<string>();
        public static event Action Changed;

        internal static void Open(FrameworkElement anchor)
        {
            Dropdown.Toggle("privacy_activity", anchor, 275, Fill);
        }

        static void Fill(Dropdown d)
        {
            d.Add(Dropdown.Section("In use now"));
            foreach (var device in new[] { new { Name = "Microphone", Apps = MicApps, Page = "microphone" }, new { Name = "Camera", Apps = CamApps, Page = "webcam" } })
            {
                if (device.Apps.Count == 0) continue;
                d.Add(Dropdown.Info(device.Name + ": " + string.Join(", ", device.Apps.Take(5))));
                var link = Dropdown.Link(device.Name + " privacy settings", "ms-settings:privacy-" + device.Page);
                Dropdown.KeyboardAction(link, device.Name + " privacy settings", () => { Dropdown.CloseAll(); Catalog.Open("ms-settings:privacy-" + device.Page); });
                d.Add(link);
            }
            if (MicApps.Count + CamApps.Count == 0) d.Add(Dropdown.Info("No device is currently in use"));
        }

        static bool again;
        public static void Check()
        {
            if (!Settings.On("privacy_dots", true))
            {
                Dots.Visibility = Visibility.Collapsed;
                CameraActivity.Stop();
                return;
            }
            CameraActivity.Start();
            if (reading) { again = true; return; }
            reading = true;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                // (a muted mic records silence: no orange dot, like the mute light on the key)
                // (Recording() skips muted microphones itself; the registry can't tell which mic, so it's dropped while the default one is muted)
                List<string> m = (Volume.MicMuted ? new List<string>() : InUse("microphone")).Concat(Volume.Recording()).Distinct().ToList(), c = InUse("webcam");
                if (c.Count == 0 && CameraActivity.Active) c.Add("App name unavailable");
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    reading = false;
                    if (again) { again = false; Check(); }
                    Show(mic, m, "Microphone");
                    Show(cam, c, "Camera");
                    bool news = string.Join("|", m) != string.Join("|", MicApps) || string.Join("|", c) != string.Join("|", CamApps);
                    MicApps = m; CamApps = c;
                    if (news && Changed != null) Changed();
                    if (news) Dropdown.RebuildOpen("privacy_activity");
                    Dots.Visibility = m.Count + c.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
                    Motion.Recheck();
                }));
            });
        }

        static void Show(Ellipse dot, List<string> apps, string what)
        {
            dot.Visibility = apps.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            dot.ToolTip = apps.Count > 0 ? what + " in use: " + string.Join(", ", apps.Distinct()) : null;
        }

        // Apps using it now (Store apps by package name, others by exe)
        public static List<string> InUse(string what)
        {
            var list = new List<string>();
            string path = @"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\" + what;
            foreach (RegistryKey hive in new[] { Registry.CurrentUser, Registry.LocalMachine })
            {
                try
                {
                    using (RegistryKey root = hive.OpenSubKey(path))
                    {
                        if (root == null) continue;
                        Scan(root, list, false);
                        using (RegistryKey np = root.OpenSubKey("NonPackaged"))
                            if (np != null) Scan(np, list, true);
                    }
                }
                catch (Exception e) { Log.Write("privacy dots: " + e.Message); }
            }
            return list;
        }

        static void Scan(RegistryKey k, List<string> list, bool exe)
        {
            foreach (string name in k.GetSubKeyNames())
            {
                if (name == "NonPackaged") continue;
                using (RegistryKey a = k.OpenSubKey(name))
                {
                    if (a == null) continue;
                    if (Active(a)) list.Add(Name(name, exe));
                }
            }
        }

        static bool Active(RegistryKey entry)
        {
            if (OpenUsage(entry.GetValue("LastUsedTimeStart"), entry.GetValue("LastUsedTimeStop"))) return true;
            foreach (string name in entry.GetSubKeyNames())
            using (RegistryKey child = entry.OpenSubKey(name))
                if (child != null && Active(child)) return true;
            return false;
        }

        static bool OpenUsage(object start, object stop)
        {
            return (start is long || start is int) && Convert.ToInt64(start) > 0 &&
                (stop is long || stop is int) && Convert.ToInt64(stop) == 0;
        }

        public static string CheckUsage()
        {
            bool ok = OpenUsage(100L, 0L) && OpenUsage(100L, 0) && !OpenUsage(100L, 105L) &&
                !OpenUsage(100L, null) && !OpenUsage(null, 0L);
            return (ok ? "PASS" : "FAIL") + " privacy dots: distinguish active and stopped usage";
        }

        public static string Name(string key, bool exe)
        {
            if (exe) return System.IO.Path.GetFileNameWithoutExtension(key.Replace('#', '\\'));
            string pkg = key.Split('_')[0]; // "Microsoft.WindowsCamera_8wekyb3d8bbwe" -> "WindowsCamera"
            return pkg.Substring(pkg.LastIndexOf('.') + 1);
        }
    }
}
