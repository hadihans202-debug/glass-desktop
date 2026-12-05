// The Bluetooth menu's actions: connect/disconnect paired headphones and speakers, and pair nearby devices.
// Classic Bluetooth audio connects through its audio driver: asking the driver's filter for a "one-shot reconnect"
// (or disconnect) is what Windows Settings and ToothTray do; there is no public WinRT call for it. Other devices
// (controllers, mice) connect from their own side, so for those the menu only says to switch them on.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Threading;
using Windows.Devices.Bluetooth;
using Windows.Devices.Enumeration;

namespace Glass
{
    public static class BtConnect
    {
        static readonly Dictionary<string, string> status = new Dictionary<string, string>(); // device id -> "Connecting…", "Paired", an error (UI thread)
        static readonly Dictionary<string, DeviceInformation> nearby = new Dictionary<string, DeviceInformation>(); // unpaired devices heard while the menu is open
        static List<DeviceWatcher> watchers;
        static Dropdown menu;
        static bool queued; // a redraw is on its way
        public static HashSet<Guid> Audio = new HashSet<Guid>(); // containers of paired devices with Bluetooth audio (headphones, speakers)

        // Called by every build of the menu: the first one starts the nearby scan, closing the menu stops it (battery)
        public static void Open(Dropdown d)
        {
            if (menu == d) return;
            Stop();
            menu = d;
            d.Closed += (s, e) => { if (menu == d) Stop(); };
            Bluetooth.Changed += Redraw;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var a = new HashSet<Guid>(Volume.BtAudio().Select(x => x.Container));
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { Audio = a; Redraw(); }));
            });
            watchers = new List<DeviceWatcher>();
            try
            {
                foreach (string aqs in new[] { BluetoothDevice.GetDeviceSelectorFromPairingState(false), BluetoothLEDevice.GetDeviceSelectorFromPairingState(false) })
                {
                    DeviceWatcher w = DeviceInformation.CreateWatcher(aqs, null, DeviceInformationKind.AssociationEndpoint);
                    // Redraw only when a named device comes or goes: LE devices update their signal many times a second
                    w.Added += (x, i) => { lock (nearby) { if (!nearby.ContainsKey(i.Id) && !heard.Contains(i.Id)) heard.Add(i.Id); nearby[i.Id] = i; } if (Named(i)) Soon(); };
                    w.Updated += (x, u) =>
                    {
                        DeviceInformation i;
                        lock (nearby) if (!nearby.TryGetValue(u.Id, out i)) return;
                        bool was = Named(i);
                        i.Update(u);
                        if (Named(i) != was) Soon();
                    };
                    w.Removed += (x, u) => { DeviceInformation i; lock (nearby) { nearby.TryGetValue(u.Id, out i); nearby.Remove(u.Id); } if (i != null && Named(i)) Soon(); };
                    watchers.Add(w);
                    w.Start();
                }
            }
            catch (Exception e) { Log.Write("bluetooth scan: " + e.Message); }
        }

        public static void Stop()
        {
            menu = null;
            Bluetooth.Changed -= Redraw;
            if (watchers != null) foreach (DeviceWatcher w in watchers) try { w.Stop(); } catch { } // (throws if it already stopped itself, e.g. radio off)
            watchers = null;
            lock (nearby) { nearby.Clear(); heard.Clear(); }
            status.Clear();
        }

        static bool Named(DeviceInformation i) { return !string.IsNullOrWhiteSpace(i.Name); }

        // Unpaired devices with a name, heard since the menu opened
        static readonly List<string> heard = new List<string>(); // ids in the order first heard: new devices go to the end, rows never jump under the mouse
        public static List<DeviceInformation> Nearby() { lock (nearby) return heard.Where(nearby.ContainsKey).Select(id => nearby[id]).Where(Named).ToList(); }

        // The row's state text, or null; a finished connect/disconnect drops its "…"
        public static string Status(string id, bool connected)
        {
            string s;
            if (!status.TryGetValue(id, out s)) return null;
            if (connected ? s == "Connecting…" || s == "Paired" : s == "Disconnecting…") { status.Remove(id); return null; }
            return s;
        }

        static bool Busy(string id) { string s; return status.TryGetValue(id, out s) && s.EndsWith("…"); }

        static void Say(string id, string text) { if (menu == null) return; status[id] = text; Redraw(); }

        // If the row still says it's working after that long, it didn't work
        static void GiveUp(string id, int seconds, string text) { After(seconds * 1000, () => { if (Busy(id)) Say(id, text); }); }

        static void After(int ms, Action then)
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
            t.Tick += (s, e) => { t.Stop(); then(); };
            t.Start();
        }

        static void Soon() { App.Wpf.Dispatcher.BeginInvoke(new Action(Redraw)); }

        // At most ~2 redraws a second while devices come and go
        static void Redraw()
        {
            if (queued || menu == null) return;
            queued = true;
            After(500, () => { queued = false; if (menu != null && menu.IsVisible) menu.Rebuild(); });
        }

        // Click on a paired device: headphones/speakers connect or disconnect; anything else only connects from its own side
        public static void Click(string id, Guid box, bool connected)
        {
            if (Busy(id)) return;
            Say(id, connected ? "Disconnecting…" : "Connecting…");
            ThreadPool.QueueUserWorkItem(_ =>
            {
                bool audio = box != Guid.Empty && Volume.BtOneShot(box, !connected);
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!audio) Say(id, connected ? "Turn the device off to disconnect" : "Turn the device on to connect");
                    else GiveUp(id, 15, connected ? "Couldn't disconnect" : "Couldn't connect (is it on and nearby?)"); // the paired watcher's change clears the "…"
                }));
            });
        }

        // Click on a nearby device: pair it, showing the PIN when Windows has one (type it on a keyboard). Devices that ask
        // "do these numbers match?" (phones, PCs) aren't auto-accepted: they fail with a hint to pair in Settings
        public static void Pair(DeviceInformation dev)
        {
            string id = dev.Id;
            if (Busy(id)) return;
            Say(id, "Pairing…");
            DeviceInformationCustomPairing custom = dev.Pairing.Custom;
            custom.PairingRequested += (s, a) =>
            {
                string pin = a.Pin;
                if (!string.IsNullOrEmpty(pin)) App.Wpf.Dispatcher.BeginInvoke(new Action(() => Say(id, "PIN " + pin + " · Pairing…")));
                a.Accept();
            };
            // (a device that wants a PIN typed here, ProvidePin, isn't offered: it fails with a message and pairs in Settings)
            WinRt.Then(custom.PairAsync(DevicePairingKinds.ConfirmOnly | DevicePairingKinds.DisplayPin), r =>
            {
                bool ok = r.Status == DevicePairingResultStatus.Paired || r.Status == DevicePairingResultStatus.AlreadyPaired;
                Say(id, ok ? "Paired" : "Couldn't pair: " + Regex.Replace(r.Status.ToString(), "(?<=[a-z])(?=[A-Z])", " ").ToLower());
                // Windows usually connects new headphones by itself; if not, connect them once their audio driver is in
                if (ok) After(6000, () =>
                {
                    var p = Bluetooth.Paired().FirstOrDefault(x => x.Item1 == id);
                    if (p != null && !p.Item4 && p.Item3 != Guid.Empty) ThreadPool.QueueUserWorkItem(_ => Volume.BtOneShot(p.Item3, true));
                });
            });
            GiveUp(id, 60, "Couldn't pair (put it in pairing mode and try again)");
        }
    }

    public static partial class Volume
    {
        public class BtAudioDevice { public Guid Container; public string Name; public bool Active; public List<string> Filters = new List<string>(); public int Result; }

        // Bluetooth headphones/speakers Windows has audio outputs for (one entry per device), with their Bluetooth audio
        // driver filters ("bthenum" = stereo, "bthhfenum" = hands-free), the same walk as ToothTray
        public static List<BtAudioDevice> BtAudio() { return BtWalk(Guid.Empty, -1); }

        // Asks each Bluetooth audio filter of that device for a one-shot reconnect (or disconnect); false if it has none
        public static bool BtOneShot(Guid container, bool connect) { return BtWalk(container, connect ? 0 : 1).Any(b => b.Filters.Count > 0); }

        static List<BtAudioDevice> BtWalk(Guid only, int property)
        {
            var found = new Dictionary<Guid, BtAudioDevice>();
            var en = (IMMDeviceEnumeratorAll)NewEnumerator();
            try
            {
                IMMDeviceCollection all;
                en.EnumAudioEndpoints(0, 0xF, out all); // outputs in every state: a switched-off headset's are "unplugged"
                int n;
                all.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IMMDevice dev = null; IPropertyStore store = null;
                    try
                    {
                        all.Item(i, out dev);
                        dev.OpenPropertyStore(0, out store);
                        Guid box;
                        if (!Guid.TryParse(PropText(store, "8c7ed206-3f8a-4827-b3ab-ae9e1faefc6c", 2) ?? "", out box) || (only != Guid.Empty && box != only)) continue; // PKEY_Device_ContainerId
                        int state;
                        ((IMMDeviceAll)dev).GetState(out state);
                        object o; Guid iid = typeof(IDeviceTopology).GUID;
                        dev.Activate(ref iid, 23, IntPtr.Zero, out o);
                        var topo = (IDeviceTopology)o;
                        int c;
                        topo.GetConnectorCount(out c);
                        for (int k = 0; k < c; k++)
                        {
                            IConnector con; string peer;
                            topo.GetConnector(k, out con);
                            bool linked = con.GetDeviceIdConnectedTo(out peer) == 0;
                            Marshal.ReleaseComObject(con);
                            if (!linked || !Regex.IsMatch(peer, "bthenum|bthhfenum", RegexOptions.IgnoreCase)) continue;
                            BtAudioDevice b;
                            if (!found.TryGetValue(box, out b)) found[box] = b = new BtAudioDevice { Container = box, Name = PropText(store, "026e516e-b814-414b-83cd-856d6fef4822", 2) }; // PKEY_DeviceInterface_FriendlyName
                            b.Active |= state == 1; // DEVICE_STATE_ACTIVE
                            if (b.Filters.Contains(peer)) continue;
                            b.Filters.Add(peer);
                            if (property >= 0) b.Result = OneShot(en, peer, property);
                        }
                        Marshal.ReleaseComObject(topo);
                    }
                    catch (Exception e) { Log.Write("bt audio: " + e.Message); }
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
            return found.Values.ToList();
        }

        // KSPROPERTY_ONESHOT_RECONNECT (0) / _DISCONNECT (1) of KSPROPSETID_BtAudio, sent as a GET with no data
        static int OneShot(IMMDeviceEnumeratorAll en, string filter, int property)
        {
            IMMDevice f;
            en.GetDevice(filter, out f);
            object o; Guid iid = typeof(IKsControl).GUID;
            f.Activate(ref iid, 23, IntPtr.Zero, out o);
            var p = new KsIdentifier { Set = new Guid("7FA06C40-B8F6-4C7E-8556-E8C33A12E54D"), Id = property, Flags = 1 }; // KSPROPERTY_TYPE_GET
            int got, hr = ((IKsControl)o).KsProperty(ref p, Marshal.SizeOf(typeof(KsIdentifier)), IntPtr.Zero, 0, out got);
            if (hr != 0) Log.Write("bt one-shot " + property + " hr=0x" + hr.ToString("X8") + " " + filter);
            Marshal.ReleaseComObject(o);
            Marshal.ReleaseComObject(f);
            return hr;
        }

        // A text (VT_LPWSTR) or GUID (VT_CLSID) property, as text
        static string PropText(IPropertyStore store, string fmtid, int pid)
        {
            var key = new PropKey { Fmtid = new Guid(fmtid), Pid = pid };
            PropVariant v;
            if (store == null || store.GetValue(ref key, out v) != 0) return null;
            try { return v.Vt == 31 ? Marshal.PtrToStringUni(v.Ptr) : v.Vt == 72 ? ((Guid)Marshal.PtrToStructure(v.Ptr, typeof(Guid))).ToString() : null; }
            finally { PropVariantClear(ref v); }
        }

        // Fuller views of interfaces declared in ControlCenter.cs (same IIDs; the cast asks the object for them)
        [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDeviceEnumeratorAll
        {
            int EnumAudioEndpoints(int flow, int stateMask, out IMMDeviceCollection devices);
            [PreserveSig] int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device);
            int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice device);
        }
        [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDeviceAll
        {
            int Activate(ref Guid iid, int clsCtx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
            int OpenPropertyStore(int access, out IPropertyStore store);
            int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
            int GetState(out int state);
        }
        [ComImport, Guid("2A07407E-6497-4A18-9787-32F79BD0D98F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IDeviceTopology { int GetConnectorCount(out int n); int GetConnector(int i, out IConnector c); }
        [ComImport, Guid("9C2C4058-23F5-41DE-877A-DF3AF236A09E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IConnector
        {
            int _GetType(out int t); int GetDataFlow(out int f); int ConnectTo(IntPtr to); int Disconnect(); int IsConnected(out int yes);
            int GetConnectedTo(out IntPtr to); int GetConnectorIdConnectedTo([MarshalAs(UnmanagedType.LPWStr)] out string id);
            [PreserveSig] int GetDeviceIdConnectedTo([MarshalAs(UnmanagedType.LPWStr)] out string id);
        }
        [ComImport, Guid("28F54685-06FD-11D2-B27A-00A0C9223196"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IKsControl { [PreserveSig] int KsProperty(ref KsIdentifier p, int length, IntPtr data, int dataLength, out int returned); }
        [StructLayout(LayoutKind.Sequential)] struct KsIdentifier { public Guid Set; public int Id; public int Flags; }
    }
}
