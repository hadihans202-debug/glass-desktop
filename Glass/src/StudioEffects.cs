// Windows Studio Effects (the camera's NPU effects: background blur, eye contact, automatic framing, portrait light) for
// Control Center. Read and set through Windows' own camera defaults (IMFCameraConfigurationManager, Windows 11: the store
// Settings > Camera writes): the camera is never opened, so its light stays off and no app loses it. A change applies the
// next time an app starts the camera (an app streaming now keeps what it has). Voice focus is a microphone effect with no
// such store: Control Center links it to Settings instead.
// Probed 12-12 on this laptop (read-only): the store held the background blur the owner set in Settings (flags 5 =
// blur + portrait blur), id 41 of the extended camera controls, "post-start", filter scope.
using System;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32;

namespace Glass
{
    public static class StudioEffects
    {
        public const int Blur = 0, EyeContact = 1, Framing = 2, Light = 3; // the camera effects, in Names order (Voice focus is 4)
        public static readonly string[] Names = { "Background blur", "Eye contact", "Auto framing", "Portrait light", "Voice focus" };
        public static readonly string[] Glyphs = { "\uE7B3", "\uE890", "\uE9A6", "\uE793", "\uE720" };
        static readonly ulong[] state = new ulong[4]; // each effect's flags in the store (0 = off)
        public static bool Known { get; private set; } // read at least once
        public static bool Missing { get; private set; } // no Studio Effects camera here
        public static bool On(int effect) { return effect >= 0 && effect < 4 && state[effect] != 0; }
        public static bool Any { get { return state[0] != 0 || state[1] != 0 || state[2] != 0 || state[3] != 0; } }

        // The KS property of each effect: the extended camera controls (ksmedia.h) or the Studio Effects' own set
        static readonly Guid Extended = new Guid("1CB79112-C0D2-4213-9CA6-CD4FDB927972"), Studio = new Guid("1666D655-21A6-4982-9728-52C39E869F90");
        static readonly Guid[] Sets = { Extended, Extended, Extended, Studio };
        static readonly uint[] Ids = { 41, 40, 43, 1 }; // BACKGROUNDSEGMENTATION, EYEGAZECORRECTION, DIGITALWINDOW, WINDOWSSTUDIO_STAGELIGHT
        static readonly ulong[] OnFlags = { 1, 1, 1, 1 }; // BLUR, EYEGAZECORRECTION_ON, AUTOFACEFRAMING, STAGELIGHT_ON (a flag kept from Settings wins)
        static readonly uint[] Sizes = { 40, 40, 64, 40 }; // header (32) + a value (8); framing: + DIGITALWINDOW_SETTING (3 doubles + ULONG, 32)
        const int PostStart = 1;
        const uint FilterScope = 0xFFFFFFFF;

        // The Studio Effects camera's link (its interface key carries FSMEnableMsEffects = 1); null = none
        public static string Link()
        {
            try
            {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\DeviceClasses\{e5323777-f976-4f5b-9b55-b94699c46e44}"))
                {
                    if (k == null) return null;
                    foreach (string n in k.GetSubKeyNames())
                        using (RegistryKey p = k.OpenSubKey(n + @"\#GLOBAL\Device Parameters"))
                            if (n.StartsWith("##?#") && p != null && Convert.ToInt32(p.GetValue("FSMEnableMsEffects", 0)) == 1)
                                return @"\\?\" + n.Substring(4) + @"\GLOBAL";
                }
            }
            catch (Exception e) { Log.Write("studio link: " + e.GetType().Name); }
            return null;
        }

        // Reads the store off the UI thread, then done() on it
        public static void Refresh(Action done) { Work(-1, false, done); }

        // Turns one camera effect on or off in the store, then done() (with the state read back)
        public static void Set(int effect, bool on, Action done) { Work(effect, on, done); }

        static readonly object gate = new object();
        static void Work(int effect, bool on, Action done)
        {
            var ui = System.Windows.Threading.Dispatcher.CurrentDispatcher;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                lock (gate)
                    try { Run(effect, on); }
                    catch (Exception e) { Log.Write("studio effects: " + e.GetType().Name + " " + e.Message); }
                if (done != null) ui.BeginInvoke(done);
            });
        }

        [DllImport("mfplat.dll")] static extern int MFStartup(uint version, uint flags);
        [DllImport("mfplat.dll")] static extern int MFCreateAttributes(out IMFAttributes a, uint size);
        static bool started;

        static void Run(int effect, bool on)
        {
            string link = Link();
            Missing = link == null;
            if (Missing) return;
            if (!started) { MFStartup(0x20070, 1); started = true; } // MF_VERSION, MFSTARTUP_LITE
            var mgr = (IConfigManager)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("6C92B540-5854-4A17-92B6-AC89C96E9683"))); // CLSID_CameraConfigurationManager
            IMFAttributes at = null; IDefaultsCollection c = null;
            try
            {
                Check(MFCreateAttributes(out at, 1));
                Guid key = new Guid("58f0aad8-22bf-4f8a-bb3d-d2c4978c6e2f"); // MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK
                Check(at.SetString(ref key, link));
                Check(mgr.LoadDefaults(at, out c));
                if (effect >= 0)
                {
                    IDefaults d;
                    Guid set = Sets[effect];
                    Check(set == Extended ? c.GetOrAddExtendedControl(PostStart, Ids[effect], FilterScope, Sizes[effect], out d)
                                          : c.GetOrAddControl(PostStart, ref set, Ids[effect], 24, Sizes[effect], out d));
                    try
                    {
                        IntPtr ctl, data; uint cs, ds;
                        Check(d.LockControlData(out ctl, out cs, out data, out ds));
                        try
                        {
                            if (ds < Sizes[effect] || cs < 24) throw new InvalidOperationException("control size " + cs + "/" + ds);
                            var blob = new byte[ds];
                            Marshal.Copy(data, blob, 0, (int)ds);
                            ulong was = BitConverter.ToUInt64(blob, 16);
                            if (was != 0) Settings.Set("studio_flags_" + effect, was.ToString()); // (portrait blur and such come back as they were)
                            ulong keep; if (!ulong.TryParse(Settings.Get("studio_flags_" + effect, ""), out keep) || keep == 0) keep = OnFlags[effect];
                            if (BitConverter.ToUInt32(blob, 0) == 1) Array.Copy(BitConverter.GetBytes(on ? keep : 0), 0, blob, 16, 8); // (an entry Settings wrote: only its flags change)
                            else Fill(blob, effect, on ? keep : 0);
                            Marshal.Copy(blob, 0, data, (int)ds);
                            var prop = Property(set, Ids[effect]);
                            Marshal.Copy(prop, 0, ctl, 24);
                        }
                        finally { d.UnlockControlData(); }
                    }
                    finally { Marshal.ReleaseComObject(d); }
                    Check(mgr.SaveDefaults(c));
                    Log.Write("studio effects: " + Names[effect] + (on ? " on" : " off"));
                }
                Read(c);
                Known = true;
            }
            finally
            {
                if (c != null) Marshal.ReleaseComObject(c);
                if (at != null) Marshal.ReleaseComObject(at);
                try { mgr.Shutdown(); } catch { }
                Marshal.ReleaseComObject(mgr);
            }
        }

        static void Read(IDefaultsCollection c)
        {
            var now = new ulong[4];
            uint n = c.GetControlCount();
            for (uint i = 0; i < n; i++)
            {
                IDefaults d;
                if (c.GetControl(i, out d) != 0 || d == null) continue;
                try
                {
                    IntPtr ctl, data; uint cs, ds;
                    if (d.LockControlData(out ctl, out cs, out data, out ds) != 0) continue;
                    try
                    {
                        if (cs < 24 || ds < 40 || data == IntPtr.Zero) continue;
                        var prop = new byte[24]; Marshal.Copy(ctl, prop, 0, 24);
                        var head = new byte[24]; Marshal.Copy(data, head, 0, 24);
                        int k = Which(prop);
                        if (k >= 0) now[k] = BitConverter.ToUInt64(head, 16);
                    }
                    finally { d.UnlockControlData(); }
                }
                finally { Marshal.ReleaseComObject(d); }
            }
            Array.Copy(now, state, 4);
        }

        // ---- the bytes (pure, checked by Check())

        // KSPROPERTY: Set, Id, Flags = KSPROPERTY_TYPE_SET (as Settings writes it)
        public static byte[] Property(Guid set, uint id)
        {
            var b = new byte[24];
            Array.Copy(set.ToByteArray(), b, 16);
            Array.Copy(BitConverter.GetBytes(id), 0, b, 16, 4);
            Array.Copy(BitConverter.GetBytes(2u), 0, b, 20, 4);
            return b;
        }

        // Which effect a KSPROPERTY is (-1: none of ours)
        public static int Which(byte[] prop)
        {
            var set = new Guid(Sub(prop, 0, 16));
            uint id = BitConverter.ToUInt32(prop, 16);
            for (int k = 0; k < 4; k++) if (Sets[k] == set && Ids[k] == id) return k;
            return -1;
        }

        // KSCAMERA_EXTENDEDPROP_HEADER (Version 1, PinId filter scope, Size, Result 0, Flags, Capability 0) and the value;
        // framing: the digital window covers the whole picture (origin 0,0, size 1.0)
        public static void Fill(byte[] blob, int effect, ulong flags)
        {
            Array.Clear(blob, 0, blob.Length);
            Array.Copy(BitConverter.GetBytes(1u), 0, blob, 0, 4);
            Array.Copy(BitConverter.GetBytes(FilterScope), 0, blob, 4, 4);
            Array.Copy(BitConverter.GetBytes((uint)blob.Length), 0, blob, 8, 4);
            Array.Copy(BitConverter.GetBytes(flags), 0, blob, 16, 8);
            if (effect == Framing && blob.Length >= 64) Array.Copy(BitConverter.GetBytes(1.0), 0, blob, 48, 8);
        }

        static byte[] Sub(byte[] a, int o, int n) { var r = new byte[n]; Array.Copy(a, o, r, 0, n); return r; }
        static void Check(int hr) { if (hr < 0) Marshal.ThrowExceptionForHR(hr); }

        public static string Check()
        {
            var p = Property(Extended, 41);
            if (BitConverter.ToString(p) != "12-91-B7-1C-D2-C0-13-42-9C-A6-CD-4F-DB-92-79-72-29-00-00-00-02-00-00-00") return "studio: KSPROPERTY bytes differ from what Settings wrote";
            if (Which(p) != Blur || Which(Property(Studio, 1)) != Light || Which(Property(Studio, 2)) != -1) return "studio: Which";
            var b = new byte[40]; Fill(b, Blur, 5);
            if (BitConverter.ToString(b, 0, 24) != "01-00-00-00-FF-FF-FF-FF-28-00-00-00-00-00-00-00-05-00-00-00-00-00-00-00") return "studio: header bytes differ from what Settings wrote";
            var f = new byte[64]; Fill(f, Framing, 1);
            if (BitConverter.ToDouble(f, 48) != 1.0 || BitConverter.ToUInt32(f, 8) != 64) return "studio: framing window";
            return null;
        }

        // ---- COM (mfidl.h, Windows 11 SDK); unused slots are placeholders that keep the vtable order
        [ComImport, Guid("2cd2d921-c447-44a7-a13c-4adabfc247e3"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMFAttributes
        {
            void GetItem(); void GetItemType(); void CompareItem(); void Compare(); void GetUINT32(); void GetUINT64(); void GetDouble(); void GetGUID();
            void GetStringLength(); void GetString(); void GetAllocatedString(); void GetBlobSize(); void GetBlob(); void GetAllocatedBlob(); void GetUnknown();
            void SetItem(); void DeleteItem(); void DeleteAllItems(); void SetUINT32(); void SetUINT64(); void SetDouble(); void SetGUID();
            [PreserveSig] int SetString([In] ref Guid key, [MarshalAs(UnmanagedType.LPWStr)] string value);
            void SetBlob(); void SetUnknown(); void LockStore(); void UnlockStore(); void GetCount(); void GetItemByIndex(); void CopyAllItems();
        }

        [ComImport, Guid("92D43D0F-54A8-4BAE-96DA-356D259A5C26"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IDefaultsCollection // : IMFAttributes (its 30 methods first)
        {
            void a0(); void a1(); void a2(); void a3(); void a4(); void a5(); void a6(); void a7(); void a8(); void a9();
            void b0(); void b1(); void b2(); void b3(); void b4(); void b5(); void b6(); void b7(); void b8(); void b9();
            void c0(); void c1(); void c2(); void c3(); void c4(); void c5(); void c6(); void c7(); void c8(); void c9();
            [PreserveSig] uint GetControlCount();
            [PreserveSig] int GetControl(uint index, out IDefaults d);
            [PreserveSig] int GetOrAddExtendedControl(int configType, uint controlId, uint streamId, uint dataSize, out IDefaults d);
            [PreserveSig] int GetOrAddControl(int configType, [In] ref Guid controlSet, uint controlId, uint controlSize, uint dataSize, out IDefaults d);
        }

        [ComImport, Guid("75510662-B034-48F4-88A7-8DE61DAA4AF9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IDefaults
        {
            [PreserveSig] int GetConfigType();
            [PreserveSig] int GetRangeInfo(IntPtr info);
            [PreserveSig] int LockControlData(out IntPtr control, out uint controlSize, out IntPtr data, out uint dataSize);
            [PreserveSig] int UnlockControlData();
        }

        [ComImport, Guid("A624F617-4704-4206-8A6D-EBDA4A093985"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IConfigManager
        {
            [PreserveSig] int LoadDefaults(IMFAttributes camera, out IDefaultsCollection c);
            [PreserveSig] int SaveDefaults(IDefaultsCollection c);
            [PreserveSig] void Shutdown();
        }
    }
}
