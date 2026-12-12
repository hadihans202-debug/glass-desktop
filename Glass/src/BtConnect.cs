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
            var made = new List<DeviceWatcher>();
            watchers = made;
            ThreadPool.QueueUserWorkItem(_ => Watch(made)); // (making and starting the two watchers took ~10 ms of the menu's opening)
        }

        static void Watch(List<DeviceWatcher> made)
        {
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
                    lock (made) { if (watchers != made) return; made.Add(w); w.Start(); } // (Stop came first: never started)
                }
            }
            catch (Exception e) { Log.Write("bluetooth scan: " + e.Message); }
        }

        public static void Stop()
        {
            menu = null;
            Bluetooth.Changed -= Redraw;
            var ws = watchers;
            watchers = null;
            if (ws != null) lock (ws) { foreach (DeviceWatcher w in ws) try { w.Stop(); } catch { } ws.Clear(); } // (throws if it already stopped itself, e.g. radio off)
            lock (nearby) { nearby.Clear(); heard.Clear(); }
            status.Clear();
        }

        static bool Named(DeviceInformation i) { return !string.IsNullOrWhiteSpace(i.Name); }

        // Unpaired devices with a name, heard since the menu opened
        static readonly List<string> heard = new List<string>(); // ids in the order first heard: new devices go to the end, rows never jump under the mouse
        public static List<DeviceInformation> Nearby() { lock (nearby) return heard.Where(nearby.ContainsKey).Select(id => nearby[id]).Where(Named).ToList(); }

        // The row's state text, or null. A finished connect/disconnect says so for 3 s ("Connected ✓", "Disconnected"); a hint
        // or an error that the device's state has since answered goes away
        public static string Status(string id, bool connected)
        {
            string s;
            if (!status.TryGetValue(id, out s)) return null;
            string done = connected ? (s == "Connecting…" || s == "Paired" ? "Connected ✓" : null) : (s == "Disconnecting…" ? "Disconnected" : null);
            if (done != null)
            {
                status[id] = done;
                After(3000, () => { string now; if (status.TryGetValue(id, out now) && now == done) { status.Remove(id); Redraw(); } });
                return done;
            }
            if (connected ? s.EndsWith(" to connect") || s.StartsWith("Couldn't connect") : s.EndsWith(" to disconnect") || s == "Couldn't disconnect") { status.Remove(id); return null; }
            return s;
        }

        static bool Busy(string id) { string s; return status.TryGetValue(id, out s) && s.EndsWith("…"); }

        static void Say(string id, string text) { if (menu == null) return; status[id] = text; Redraw(); Motion.Recheck(); }

        // A device is connecting from the menu (the bar's Bluetooth icon ripples: Settings > Animations)
        public static bool Connecting { get { return menu != null && status.Values.Any(v => v == "Connecting…"); } }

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

        // Click on a paired device. Disconnect: any classic Bluetooth device's link is dropped by the Bluetooth stack (headphones,
        // a car, a classic mouse); Bluetooth LE ones (an Xbox controller) can't be, so the row says how. Connect: headphones and
        // speakers through their audio driver (also Windows' audio offload, e.g. AMD's); others connect from their own side.
        // The row then says what happened: "Connecting…" -> "Connected ✓", or why not.
        public static void Click(string id, Guid box, bool connected)
        {
            if (Busy(id)) return;
            var p = Bluetooth.Paired().FirstOrDefault(x => x.Item1 == id);
            string name = p != null ? p.Item2 : "";
            ulong addr = Address(id);
            if (connected && addr == 0) { Say(id, Hint(name, false)); return; }
            Say(id, connected ? "Disconnecting…" : "Connecting…");
            ThreadPool.QueueUserWorkItem(_ =>
            {
                bool sent = connected ? Drop(addr) : box != Guid.Empty && Volume.BtOneShot(box, true);
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!sent) Say(id, connected ? "Couldn't disconnect" : Hint(name, true));
                    else GiveUp(id, connected ? 10 : 15, connected ? "Couldn't disconnect" : "Couldn't connect: is it on and nearby?"); // the paired watcher's change ends the "…"
                }));
            });
        }

        // What to do on the device itself (rows end "to connect" / "to disconnect": Status drops them once it happened)
        static string Hint(string name, bool connect)
        {
            if (Regex.IsMatch(name ?? "", "xbox", RegexOptions.IgnoreCase)) return connect ? "Press its Xbox button to connect" : "Hold its Xbox button to disconnect";
            return connect ? "Switch it on to connect" : "Switch it off to disconnect";
        }

        // The device's Bluetooth address from its paired-device id ("Bluetooth#Bluetooth<radio>-<device>"); 0 for Bluetooth LE
        internal static ulong Address(string id)
        {
            Match m = Regex.Match(id ?? "", @"^Bluetooth#Bluetooth[0-9a-f:]{17}-([0-9a-f:]{17})$", RegexOptions.IgnoreCase);
            return m.Success ? Convert.ToUInt64(m.Groups[1].Value.Replace(":", ""), 16) : 0;
        }

        [StructLayout(LayoutKind.Sequential)] struct FindParams { public int Size; }
        [DllImport("bthprops.cpl", SetLastError = true)] static extern IntPtr BluetoothFindFirstRadio(ref FindParams p, out IntPtr radio);
        [DllImport("bthprops.cpl")] static extern bool BluetoothFindRadioClose(IntPtr find);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool DeviceIoControl(IntPtr h, uint code, ref ulong addr, int inSize, IntPtr outBuf, int outSize, out int got, IntPtr overlapped);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        // IOCTL_BTH_DISCONNECT_DEVICE on the radio: the whole link goes (every profile), the device stays paired
        static bool Drop(ulong addr)
        {
            var fp = new FindParams { Size = 4 };
            IntPtr radio, find = BluetoothFindFirstRadio(ref fp, out radio);
            if (find == IntPtr.Zero) { Log.Write("bt disconnect: no radio, error " + Marshal.GetLastWin32Error()); return false; }
            BluetoothFindRadioClose(find);
            try
            {
                int got;
                if (DeviceIoControl(radio, 0x41000C, ref addr, 8, IntPtr.Zero, 0, out got, IntPtr.Zero)) return true;
                Log.Write("bt disconnect: error " + Marshal.GetLastWin32Error());
                return false;
            }
            finally { CloseHandle(radio); }
        }

        // Self-check (CcLayout.Check): the address parse
        internal static string Check()
        {
            if (Address("Bluetooth#Bluetooth8c:17:59:aa:bb:cc-ac:80:0a:12:34:56") != 0xAC800A123456UL) return "bt address parse";
            if (Address("BluetoothLE#BluetoothLE8c:17:59:aa:bb:cc-ac:80:0a:12:34:56") != 0) return "bt LE has no address";
            if (!Hint("Xbox Wireless Controller", true).EndsWith(" to connect") || !Hint("x", false).EndsWith(" to disconnect")) return "bt hints";
            if (PlainError("RejectedByHandler", true, "Pixel") != "Not paired: the codes didn't match." || !PlainError("AuthenticationTimeout", false, "Pixel").StartsWith("Pixel didn't answer")
                || !PlainError("SomethingNew", false, "Pixel").StartsWith("Couldn't pair with Pixel")) return "bt pairing errors";
            string wifi = StatusMenus.JoinCheck();
            if (wifi != null) return wifi;
            return null;
        }

        // Click on a nearby device: pair it. ask(pin, confirm, reply): the code to show (UI thread); confirm: a phone or PC asks
        // "do these codes match?" and reply(true/false) answers it; not confirm: the code is to be typed on the device (reply
        // null). done(ok, status): the result (UI thread). Without ask (older callers) a code is accepted at once and shown on
        // the row. A device that wants a PIN typed here (ProvidePin) isn't offered: it fails and pairs in Settings.
        public static void Pair(DeviceInformation dev) { Pair(dev, null, null); }
        public static void Pair(DeviceInformation dev, Action<string, bool, Action<bool>> ask, Action<bool, string> done)
        {
            string id = dev.Id;
            if (Busy(id) && ask == null) return;
            Say(id, "Pairing…");
            DeviceInformationCustomPairing custom = dev.Pairing.Custom;
            custom.PairingRequested += (s, a) =>
            {
                string pin = a.Pin;
                if (a.PairingKind == DevicePairingKinds.ConfirmPinMatch && ask != null)
                {
                    var wait = a.GetDeferral(); // (Windows waits for the answer)
                    int answered = 0;
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => ask(pin, true, yes =>
                    {
                        if (Interlocked.Exchange(ref answered, 1) == 1) return;
                        try { if (yes) a.Accept(); } catch (Exception e) { Log.Write(e.Message); }
                        wait.Complete();
                    })));
                    return;
                }
                if (!string.IsNullOrEmpty(pin)) App.Wpf.Dispatcher.BeginInvoke(new Action(() => { Say(id, "PIN " + pin + " · Pairing…"); if (ask != null) ask(pin, false, null); }));
                a.Accept();
            };
            var kinds = DevicePairingKinds.ConfirmOnly | DevicePairingKinds.DisplayPin | (ask != null ? DevicePairingKinds.ConfirmPinMatch : DevicePairingKinds.None);
            Action<bool, string> end = (ok, st) => { if (done != null) try { done(ok, st); } catch (Exception e) { Log.Write(e); } };
            global::Windows.Foundation.IAsyncOperation<DevicePairingResult> op;
            try { op = custom.PairAsync(kinds); }
            catch (Exception e) { Log.Write(e.Message); Say(id, "Couldn't pair"); end(false, "Failed"); return; }
            WinRt.Then(op, r =>
            {
                bool ok = r.Status == DevicePairingResultStatus.Paired || r.Status == DevicePairingResultStatus.AlreadyPaired;
                Say(id, ok ? "Paired" : "Couldn't pair: " + Regex.Replace(r.Status.ToString(), "(?<=[a-z])(?=[A-Z])", " ").ToLower());
                end(ok, r.Status.ToString());
                // Windows usually connects new headphones by itself; if not, connect them once their audio driver is in
                if (ok) After(6000, () =>
                {
                    var p = Bluetooth.Paired().FirstOrDefault(x => x.Item1 == id);
                    if (p != null && !p.Item4 && p.Item3 != Guid.Empty) ThreadPool.QueueUserWorkItem(_ => Volume.BtOneShot(p.Item3, true));
                });
            }, () => { Say(id, "Couldn't pair"); end(false, "Failed"); });
            GiveUp(id, 60, "Couldn't pair (put it in pairing mode and try again)");
        }

        // A pairing result in plain words (by the status's name; refused: the owner pressed Not matching)
        internal static string PlainError(string status, bool refused, string name)
        {
            if (refused && (status == "RejectedByHandler" || status == "PairingCanceled" || status == "AuthenticationFailure" || status == "Failed")) return "Not paired: the codes didn't match.";
            switch (status)
            {
                case "AuthenticationTimeout": return name + " didn't answer in time. Put it in pairing mode and try again.";
                case "AuthenticationFailure": return "The code wasn't accepted. Try again.";
                case "PairingCanceled": case "RejectedByHandler": return "Pairing was cancelled on " + name + ".";
                case "ConnectionRejected": case "NotReadyToPair": return name + " isn't ready to pair. Put it in pairing mode and try again.";
                case "TooManyConnections": return name + " is paired with too many devices. Remove one from it and try again.";
                case "HardwareFailure": return "Bluetooth isn't working right now. Turn it off and on in Control Center.";
                case "NoSupportedProfiles": return "This PC can't use this kind of device.";
                case "AccessDenied": case "AuthenticationNotAllowed": case "ProtectionLevelCouldNotBeMet": case "RequiredHandlerNotRegistered": return "Windows didn't allow this pairing here. Try Bluetooth Settings.";
                case "OperationAlreadyInProgress": return "Already pairing. Wait a moment and try again.";
                case "RemoteDeviceHasAssociation": return name + " is already paired. Remove it in Bluetooth Settings, then pair again.";
                default: return "Couldn't pair with " + name + ". Try Bluetooth Settings.";
            }
        }    }

    public static partial class Volume
    {
        public class BtAudioDevice { public Guid Container; public List<string> Filters = new List<string>(); public int Result = -1; } // Result: 0 once a filter took the one-shot, else the first refusal

        // Bluetooth headphones/speakers Windows has audio outputs for (one entry per device), with their Bluetooth audio
        // driver filters ("bthenum" = stereo, "bthhfenum" = hands-free), the same walk as ToothTray
        public static List<BtAudioDevice> BtAudio() { return BtWalk(Guid.Empty, -1); }

        // Asks each Bluetooth audio filter of that device for a one-shot reconnect (or disconnect); false if it has none or none took it
        public static bool BtOneShot(Guid container, bool connect) { return BtWalk(container, connect ? 0 : 1).Any(b => b.Filters.Count > 0 && b.Result == 0); }

        static List<BtAudioDevice> BtWalk(Guid only, int property)
        {
            var found = new Dictionary<Guid, BtAudioDevice>();
            var en = (IMMDeviceEnumeratorAll)NewEnumerator();
            try
            {
                IMMDeviceCollection all;
                en.EnumAudioEndpoints(2, 0xF, out all); // outputs and inputs (the hands-free mic has a filter of its own), in every state: a switched-off headset's are "unplugged"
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
                            // (Windows' Bluetooth audio offload, e.g. AMD's coprocessor, routes the device through "...\topologybt..." filters)
                            if (!linked || !Regex.IsMatch(peer, @"bthenum|bthhfenum|\\topologybt", RegexOptions.IgnoreCase)) continue;
                            BtAudioDevice b;
                            if (!found.TryGetValue(box, out b)) found[box] = b = new BtAudioDevice { Container = box };
                            if (b.Filters.Contains(peer)) continue;
                            b.Filters.Add(peer);
                            if (property >= 0) { int hr = OneShot(en, peer, property); if (b.Result != 0) b.Result = hr; } // (every filter is asked; one that took it counts)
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
            try { f.Activate(ref iid, 23, IntPtr.Zero, out o); }
            catch (COMException e) { Marshal.ReleaseComObject(f); return e.ErrorCode; } // (a stale filter of an older driver path: not found, not an error)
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
