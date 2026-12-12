// What the menu bar menus and Control Center read and change: Wi-Fi/Bluetooth radios, the network, volume and
// outputs, display brightness, plus the big pill slider they share.
using System;
using System.Linq;
using System.Management;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using Windows.Devices.Radios;
using Windows.Networking.Connectivity;

namespace Glass
{
    // WinRT async calls finish on a background thread; this hands the result to the UI thread
    public static class WinRt
    {
        public static void Then<T>(global::Windows.Foundation.IAsyncOperation<T> op, Action<T> done) { Then(op, done, null); }

        // failed (optional) runs on the UI thread when the call errors or is cancelled
        public static void Then<T>(global::Windows.Foundation.IAsyncOperation<T> op, Action<T> done, Action failed)
        {
            Action fail = () => { if (failed != null) App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { failed(); } catch (Exception e) { Log.Write(e); } })); };
            op.Completed = (info, status) =>
            {
                if (status != global::Windows.Foundation.AsyncStatus.Completed) { fail(); return; }
                T result;
                try { result = info.GetResults(); } catch (Exception e) { Log.Write(e); fail(); return; }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { done(result); } catch (Exception e) { Log.Write(e); } }));
            };
        }

        // Same for calls that return nothing (a Wi-Fi scan); runs done whether it worked or not
        public static void Then(global::Windows.Foundation.IAsyncAction op, Action done)
        {
            op.Completed = (info, status) => App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { done(); } catch (Exception e) { Log.Write(e); } }));
        }
    }

    // Wi-Fi and Bluetooth on/off (the same switches as Windows' quick settings)
    public static class Radios
    {
        public static Radio Wifi, Bt;
        public static readonly System.Collections.Generic.List<Radio> All = new System.Collections.Generic.List<Radio>(); // every radio (Airplane mode)
        public static event Action Changed;
        static bool asked;

        public static void Load()
        {
            if (asked) return;
            asked = true;
            try
            {
                WinRt.Then(Radio.RequestAccessAsync(), access => WinRt.Then(Radio.GetRadiosAsync(), list =>
                {
                    foreach (Radio r in list)
                    {
                        if (r.Kind == RadioKind.WiFi && Wifi == null) Wifi = r;
                        else if (r.Kind == RadioKind.Bluetooth && Bt == null) Bt = r;
                        All.Add(r);
                        r.StateChanged += (s, e) => App.Wpf.Dispatcher.BeginInvoke(new Action(Fire));
                    }
                    Fire();
                }));
            }
            catch (Exception e) { Log.Write(e); }
        }

        static void Fire() { if (Changed != null) Changed(); }
        public static bool On(Radio r) { try { return r != null && r.State == RadioState.On; } catch { return false; } }

        public static void Toggle(Radio r)
        {
            if (r == null) return;
            try { r.SetStateAsync(On(r) ? RadioState.Off : RadioState.On); } catch (Exception e) { Log.Write(e); }
        }
    }

    public static class Net
    {
        // Network name (Wi-Fi SSID or the wired connection's name) and Wi-Fi signal bars (0-5, -1 = not Wi-Fi)
        public static bool Online = true; // the last Name(): it reaches the internet (not "No internet" or a sign-in page)

        public static string Name(out int bars)
        {
            bars = -1;
            try
            {
                ConnectionProfile p = NetworkInformation.GetInternetConnectionProfile();
                if (p == null) return null;
                Online = p.GetNetworkConnectivityLevel() == NetworkConnectivityLevel.InternetAccess;
                if (!p.IsWlanConnectionProfile) return p.ProfileName;
                byte? b = p.GetSignalBars();
                bars = b.HasValue ? b.Value : 0;
                return p.WlanConnectionProfileDetails.GetConnectedSsid();
            }
            catch { return null; }
        }
    }

    // Overall output volume (Core Audio)
    public static partial class Volume
    {
        // Made from its class id, not a [ComImport] class: Windows hands out one shared enumerator, and when the
        // visualizer (Spectrum.cs) had made it first, "new EnumeratorCom()" failed with "cannot cast to EnumeratorCom"
        static IMMDeviceEnumerator NewEnumerator() { return (IMMDeviceEnumerator)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"))); }
        [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDeviceEnumerator
        {
            int EnumAudioEndpoints(int flow, int stateMask, out IMMDeviceCollection devices);
            [PreserveSig] int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device);
        }
        [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDeviceCollection { int GetCount(out int n); int Item(int i, out IMMDevice device); }
        [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDevice
        {
            int Activate(ref Guid iid, int clsCtx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
            int OpenPropertyStore(int access, out IPropertyStore store);
            int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
        }
        [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IPropertyStore { int GetCount(out int n); int GetAt(int i, out PropKey key); [PreserveSig] int GetValue(ref PropKey key, out PropVariant v); }
        [StructLayout(LayoutKind.Sequential)] struct PropKey { public Guid Fmtid; public int Pid; }
        // PROPVARIANT is 24 bytes on x64
        [StructLayout(LayoutKind.Explicit, Size = 24)] struct PropVariant { [FieldOffset(0)] public short Vt; [FieldOffset(8)] public IntPtr Ptr; }
        [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant v);

        // Active outputs (speakers, headphones…) or microphones: name, whether it's the default, endpoint id
        public static System.Collections.Generic.List<Tuple<string, bool, string>> Devices(bool capture)
        {
            var list = new System.Collections.Generic.List<Tuple<string, bool, string>>();
            int flow = capture ? 1 : 0;
            var en = NewEnumerator();
            try
            {
                string def = null;
                IMMDevice d;
                if (en.GetDefaultAudioEndpoint(flow, 1, out d) == 0 && d != null) { d.GetId(out def); Marshal.ReleaseComObject(d); }
                IMMDeviceCollection all;
                en.EnumAudioEndpoints(flow, 1, out all); // DEVICE_STATE_ACTIVE
                int n;
                all.GetCount(out n);
                var name = new PropKey { Fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), Pid = 14 };
                for (int i = 0; i < n; i++)
                {
                    IMMDevice dev = null; IPropertyStore store = null; string id;
                    try
                    {
                        all.Item(i, out dev);
                        dev.GetId(out id);
                        dev.OpenPropertyStore(0, out store);
                        PropVariant v;
                        if (store != null && store.GetValue(ref name, out v) == 0)
                        {
                            if (v.Vt == 31) list.Add(Tuple.Create(Marshal.PtrToStringUni(v.Ptr), id == def, id)); // VT_LPWSTR
                            PropVariantClear(ref v);
                        }
                    }
                    catch { } // a device that went away mid-list
                    finally
                    {
                        if (store != null) Marshal.ReleaseComObject(store);
                        if (dev != null) Marshal.ReleaseComObject(dev);
                    }
                }
                Marshal.ReleaseComObject(all);
            }
            catch (Exception e) { Log.Write(e); }
            finally { Marshal.ReleaseComObject(en); }
            return list;
        }
        [ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioEndpointVolume
        {
            [PreserveSig] int RegisterControlChangeNotify(IAudioEndpointVolumeCallback notify);
            [PreserveSig] int UnregisterControlChangeNotify(IAudioEndpointVolumeCallback notify);
            int GetChannelCount(out int count);
            int SetMasterVolumeLevel(float db, ref Guid context);
            int SetMasterVolumeLevelScalar(float level, ref Guid context);
            int GetMasterVolumeLevel(out float db);
            int GetMasterVolumeLevelScalar(out float level);
            void _SetChannelVolumeLevel();
            void _SetChannelVolumeLevelScalar();
            void _GetChannelVolumeLevel();
            void _GetChannelVolumeLevelScalar();
            int SetMute([MarshalAs(UnmanagedType.Bool)] bool muted, ref Guid context);
            [PreserveSig] int GetMute([MarshalAs(UnmanagedType.Bool)] out bool muted);
        }

        [ComImport, Guid("657804FA-D6AD-4496-8A60-352752AF4F89"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        public interface IAudioEndpointVolumeCallback { [PreserveSig] int OnNotify(IntPtr data); }

        // Windows calls this on its own audio thread when the volume or mute changes (keys, other apps, our sliders)
        class Notice : IAudioEndpointVolumeCallback
        {
            readonly Action<bool> changed;
            public Notice(Action<bool> changed) { this.changed = changed; }
            public double Level = -1; // as of the last notice

            public int OnNotify(IntPtr data)
            {
                if (data == IntPtr.Zero) return 0;
                bool muted = Marshal.ReadInt32(data, 16) != 0; // AUDIO_VOLUME_NOTIFICATION_DATA.bMuted
                float level = BitConverter.ToSingle(BitConverter.GetBytes(Marshal.ReadInt32(data, 20)), 0); // .fMasterVolume
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { Level = level; changed(muted); }));
                return 0;
            }
        }

        public static event Action Changed;
        public static event Action<bool> MicChanged;
        public static bool Muted; // as of the last output notice
        public static double Notified { get { return notice.Level >= 0 ? notice.Level : Level; } } // the level, as of the last output notice
        static IAudioEndpointVolume watched, micWatched;
        static readonly Notice notice = new Notice(muted => { Muted = muted; if (Changed != null) Changed(); });
        static Notice micNotice;
        static string watchedId, micId;
        static bool micMuted;

        // Volume notices for the current output; cheap to call often: it only re-registers when the output changed
        public static void Watch()
        {
            try
            {
                string id = null;
                var en = NewEnumerator();
                IMMDevice d;
                if (en.GetDefaultAudioEndpoint(0, 1, out d) == 0 && d != null) { d.GetId(out id); Marshal.ReleaseComObject(d); }
                Marshal.ReleaseComObject(en);
                if (id == watchedId) return;
                watchedId = id;
                if (watched != null) { watched.UnregisterControlChangeNotify(notice); Marshal.ReleaseComObject(watched); watched = null; }
                watched = Endpoint();
                if (watched != null) { bool m; if (watched.GetMute(out m) == 0) Muted = m; watched.RegisterControlChangeNotify(notice); } // (muted before any notice: the bar still shows it)
            }
            catch (Exception e) { Log.Write(e); }
        }

        internal static bool MicAvailable { get { return micWatched != null; } }
        public static bool MicMuted { get { return micWatched != null && micMuted; } }

        public static void WatchMic()
        {
            IMMDeviceEnumerator en = null;
            IMMDevice device = null;
            IAudioEndpointVolume replacement = null;
            try
            {
                en = NewEnumerator();
                string id = null;
                if (en.GetDefaultAudioEndpoint(1, 1, out device) == 0 && device != null) device.GetId(out id); // capture, multimedia
                if (id == micId) return;
                if (micWatched != null)
                {
                    micWatched.UnregisterControlChangeNotify(micNotice);
                    Marshal.ReleaseComObject(micWatched);
                    micWatched = null;
                    micNotice = null;
                    micId = null;
                }
                if (id == null) return;

                replacement = EndpointVolume(device);
                Marshal.ThrowExceptionForHR(replacement.GetMute(out micMuted));
                Notice listener = null;
                listener = new Notice(muted =>
                {
                    if (micNotice != listener || muted == micMuted) return;
                    micMuted = muted;
                    capture = null; // (the kept session read has the old mute: the dot re-checks at once)
                    if (MicChanged != null) MicChanged(muted);
                });
                Marshal.ThrowExceptionForHR(replacement.RegisterControlChangeNotify(listener));
                micWatched = replacement;
                replacement = null;
                micNotice = listener;
                micId = id;
            }
            catch (Exception e) { Log.Write(e); }
            finally
            {
                if (replacement != null) Marshal.ReleaseComObject(replacement);
                if (device != null) Marshal.ReleaseComObject(device);
                if (en != null) Marshal.ReleaseComObject(en);
            }
        }

        static IAudioEndpointVolume EndpointVolume(IMMDevice device)
        {
            Guid iid = typeof(IAudioEndpointVolume).GUID;
            object instance;
            device.Activate(ref iid, 1, IntPtr.Zero, out instance);
            return (IAudioEndpointVolume)instance;
        }

        static IAudioEndpointVolume Endpoint()
        {
            var en = NewEnumerator();
            IMMDevice d = null;
            try
            {
                return en.GetDefaultAudioEndpoint(0, 1, out d) == 0 && d != null ? EndpointVolume(d) : null;
            }
            finally { if (d != null) Marshal.ReleaseComObject(d); Marshal.ReleaseComObject(en); }
        }

        // A slider drag: the newest level is set off the UI thread (an audio call is ~2-4 ms; a drag sends one per mouse move)
        static readonly object levelGate = new object();
        static double nextLevel = -1; static bool setting;
        public static void SetSoon(double v)
        {
            lock (levelGate) { nextLevel = Math.Max(0, Math.Min(1, v)); if (setting) return; setting = true; }
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                while (true)
                {
                    double l;
                    lock (levelGate) { l = nextLevel; nextLevel = -1; if (l < 0) { setting = false; return; } }
                    Level = l;
                }
            });
        }

        public static double Level
        {
            get
            {
                try { var v = Endpoint(); if (v == null) return 0; float l; v.GetMasterVolumeLevelScalar(out l); Marshal.ReleaseComObject(v); return l; }
                catch { return 0; }
            }
            set
            {
                try { var v = Endpoint(); if (v == null) return; Guid g = Guid.Empty; v.SetMasterVolumeLevelScalar((float)Math.Max(0, Math.Min(1, value)), ref g); Marshal.ReleaseComObject(v); }
                catch (Exception e) { Log.Write(e); }
            }
        }
    }

    // Built-in display brightness (WMI, same as Windows' slider); setting runs in the background, newest value wins
    public static class Brightness
    {
        static readonly object gate = new object();
        static int pending = -1;
        static bool busy;

        public static int Get()
        {
            try
            {
                using (var s = new ManagementObjectSearcher(@"root\wmi", "SELECT CurrentBrightness FROM WmiMonitorBrightness"))
                    foreach (ManagementObject o in s.Get()) using (o) return Convert.ToInt32(o["CurrentBrightness"]);
            }
            catch { }
            return -1;
        }

        public static void Set(int pct)
        {
            lock (gate) { pending = Math.Max(0, Math.Min(100, pct)); if (busy) return; busy = true; }
            ThreadPool.QueueUserWorkItem(_ =>
            {
                while (true)
                {
                    int v;
                    lock (gate) { v = pending; pending = -1; if (v < 0) { busy = false; return; } }
                    try
                    {
                        using (var s = new ManagementObjectSearcher(@"root\wmi", "SELECT * FROM WmiMonitorBrightnessMethods"))
                            foreach (ManagementObject o in s.Get()) using (o) o.InvokeMethod("WmiSetBrightness", new object[] { (uint)1, (byte)v });
                    }
                    catch (Exception e) { Log.Write(e); }
                }
            });
        }
    }

    // Keyboard backlight, Off/Low/Med/High (0-3), sent like G-Helper does on non-TUF ROG laptops such as this G14: HID
    // feature report 0x5A "BA C5 C4 level" to the ASUS keyboard (its ATKACPI 0x00050021 call is only used on TUF models).
    // There's no way to read the light back, so the level shown is G-Helper's saved one unless Glass set one since.
    public static class KeyboardLight
    {
        [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)] static extern int CM_Get_Device_Interface_List_Size(out int length, ref Guid cls, string device, int flags);
        [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)] static extern int CM_Get_Device_Interface_List(ref Guid cls, string device, char[] buffer, int length, int flags);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sec, uint disposition, uint flags, IntPtr template);
        [DllImport("hid.dll")] static extern bool HidD_SetFeature(Microsoft.Win32.SafeHandles.SafeFileHandle h, byte[] buffer, int length);
        [DllImport("hid.dll")] static extern bool HidD_GetPreparsedData(Microsoft.Win32.SafeHandles.SafeFileHandle h, out IntPtr data);
        [DllImport("hid.dll")] static extern bool HidD_FreePreparsedData(IntPtr data);
        [DllImport("hid.dll")] static extern int HidP_GetCaps(IntPtr data, byte[] caps); // HIDP_CAPS: 64 bytes, FeatureReportByteLength at 8

        // G-Helper's MAIN_AURA_PIDS (this G14's keyboard is 19b6)
        static readonly string[] Pids = { "1a30", "1854", "1869", "1866", "19b6", "1822", "1837", "184a", "183d", "8502", "1807", "17e0", "1abe", "1b4c", "1b6e", "1b2c", "8854", "1ce7", "1ce6", "1bf2", "1bf3", "1cd7", "1cd8", "4b42" };
        static readonly object gate = new object();
        static int mine = -1;
        static DateTime mineAt;
        static bool mineOnAc;

        static bool Plugged { get { return System.Windows.Forms.SystemInformation.PowerStatus.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online; } }

        // 0-3, -1 unknown. G-Helper puts its saved level back on plug/unplug and wake, and saves F-key changes:
        // its config (note its naming: "keyboard_brightness_ac" is the battery level) wins once it's newer than Glass's change.
        public static int Level
        {
            get
            {
                bool ac = Plugged;
                DateTime saved = DateTime.MinValue;
                try { saved = System.IO.File.GetLastWriteTimeUtc(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"GHelper\config.json")); } catch { }
                if (mine >= 0 && ac == mineOnAc && mineAt > saved) return mine;
                int v = Charge.GHelper(ac ? "keyboard_brightness" : "keyboard_brightness_ac");
                return v < 0 ? -1 : Math.Min(3, v);
            }
        }

        public static void Set(int level)
        {
            mine = level = Math.Max(0, Math.Min(3, level));
            mineAt = DateTime.UtcNow;
            mineOnAc = Plugged;
            ThreadPool.QueueUserWorkItem(_ => { lock (gate) if (Send(level) == 0) Log.Write("keyboard light: no ASUS keyboard took the level"); });
        }

        // Writes to every matching keyboard collection, like G-Helper; returns how many took it
        static int Send(int level)
        {
            int ok = 0;
            foreach (string p in Paths())
                using (var h = CreateFile(p, 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero))
                {
                    int length = FeatureLength(h);
                    if (length < 5) continue;
                    var buf = new byte[length];
                    buf[0] = 0x5A; buf[1] = 0xBA; buf[2] = 0xC5; buf[3] = 0xC4; buf[4] = (byte)level;
                    if (HidD_SetFeature(h, buf, length)) ok++; // (collections without report 0x5A refuse it)
                }
            return ok;
        }

        static int FeatureLength(Microsoft.Win32.SafeHandles.SafeFileHandle h)
        {
            IntPtr data;
            if (h.IsInvalid || !HidD_GetPreparsedData(h, out data)) return 0;
            try { var caps = new byte[64]; return HidP_GetCaps(data, caps) == 0x00110000 ? BitConverter.ToUInt16(caps, 8) : 0; }
            finally { HidD_FreePreparsedData(data); }
        }

        // HID interface paths of ASUS keyboards that are plugged in
        public static System.Collections.Generic.List<string> Paths()
        {
            var hid = new Guid("4D1E55B2-F16F-11CF-88CB-001111000030");
            var list = new System.Collections.Generic.List<string>();
            int n;
            if (CM_Get_Device_Interface_List_Size(out n, ref hid, null, 0) != 0 || n <= 1) return list;
            var buf = new char[n];
            if (CM_Get_Device_Interface_List(ref hid, null, buf, n, 0) != 0) return list;
            foreach (string p in new string(buf).Split('\0'))
                if (Pids.Any(id => p.IndexOf("vid_0b05&pid_" + id, StringComparison.OrdinalIgnoreCase) >= 0)) list.Add(p);
            return list;
        }

    }

    // Rounded slider: white fill grows from the left, icon on top. Drag, click or scroll. The fill is the full width and
    // slides (a transform, clipped by the rounded track): dragging never lays anything out again.
    public class PillSlider : Grid
    {
        // (live theme brushes: white fill on dark glass, accent blue on light, where white on white vanished)
        readonly Border track = new Border { Background = Theme.Track };
        readonly Border fill = new Border { Background = Theme.OnFill };
        readonly TranslateTransform shift = new TranslateTransform();
        readonly RectangleGeometry round = new RectangleGeometry();
        readonly TextBlock icon;
        double level;
        public Action<double> Changed;

        public PillSlider(string glyph)
        {
            Height = 30;
            Background = Brushes.Transparent;
            fill.RenderTransform = shift;
            Clip = round;
            Children.Add(track);
            Children.Add(fill);
            icon = new TextBlock { Text = glyph, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 13, Foreground = Theme.OnInk, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 0, 0), IsHitTestVisible = false };
            Children.Add(icon);
            Cursor = Cursors.Hand;
            MouseLeftButtonDown += (s, e) => { CaptureMouse(); FromX(e.GetPosition(this).X); e.Handled = true; };
            MouseMove += (s, e) => { if (IsMouseCaptured) FromX(e.GetPosition(this).X); };
            MouseLeftButtonUp += (s, e) => ReleaseMouseCapture();
            MouseWheel += (s, e) => Set(level + Math.Sign(e.Delta) * 0.05, true);
            SizeChanged += (s, e) =>
            {
                double r = ActualHeight / 2;
                track.CornerRadius = fill.CornerRadius = new CornerRadius(r);
                round.Rect = new Rect(RenderSize); round.RadiusX = round.RadiusY = r;
                icon.FontSize = Math.Min(13, ActualHeight * 0.52);
                icon.Margin = new Thickness(r * 0.62, 0, 0, 0);
                Layout();
            };
        }

        public string Glyph { set { icon.Text = value; } }
        public double Value { get { return level; } }

        void FromX(double x) { Set(ActualWidth > 0 ? x / ActualWidth : 0, true); }

        public void Set(double v, bool notify)
        {
            level = Math.Max(0, Math.Min(1, v));
            Layout();
            if (notify && Changed != null) Changed(level);
        }

        void Layout() { double w = ActualWidth; shift.X = -(w - Math.Max(ActualHeight, w * level)); }
    }

}
