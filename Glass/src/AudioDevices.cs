// Switching the default output / microphone in place (no trip to Windows Settings), the default mic's mute, and its
// live level for the Sound menu's meter
using System;
using System.Runtime.InteropServices;

namespace Glass
{
    public static partial class Volume
    {
        // Undocumented but stable since Windows 7: the same call EarTrumpet and SoundSwitch use. Only the slot order matters.
        [ComImport, Guid("f8679f50-850a-41cf-9c72-430f290290c8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IPolicyConfig
        {
            void _GetMixFormat(); void _GetDeviceFormat(); void _ResetDeviceFormat(); void _SetDeviceFormat(); void _GetProcessingPeriod();
            void _SetProcessingPeriod(); void _GetShareMode(); void _SetShareMode(); void _GetPropertyValue(); void _SetPropertyValue();
            [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string id, int role);
        }
        [ComImport, Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioMeterInformation { [PreserveSig] int GetPeakValue(out float peak); }

        // Makes the endpoint the default for all three roles (console, multimedia, communications), like Windows' Sound panel
        public static void SetDefault(string id)
        {
            object policy = null;
            try
            {
                policy = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")));
                for (int role = 0; role < 3; role++) Marshal.ThrowExceptionForHR(((IPolicyConfig)policy).SetDefaultEndpoint(id, role));
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (policy != null) Marshal.ReleaseComObject(policy); }
            ReleaseMeter(); // (it measured the old mic)
            Watch();
            WatchMic();
        }

        public static void SetMicMute(bool mute)
        {
            var en = NewEnumerator();
            IMMDevice d = null;
            try
            {
                if (en.GetDefaultAudioEndpoint(1, 1, out d) != 0 || d == null) return;
                var v = EndpointVolume(d);
                try { Guid g = Guid.Empty; v.SetMute(mute, ref g); } finally { Marshal.ReleaseComObject(v); }
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (d != null) Marshal.ReleaseComObject(d); Marshal.ReleaseComObject(en); }
        }

        static IAudioMeterInformation meter; // kept while the Sound menu is open (it's polled ~15 times a second)

        // The default mic's peak level now, 0-1 (0 when there's no mic)
        public static float MicPeak()
        {
            try
            {
                if (meter == null)
                {
                    var en = NewEnumerator();
                    IMMDevice d = null;
                    try
                    {
                        if (en.GetDefaultAudioEndpoint(1, 1, out d) != 0 || d == null) return 0;
                        Guid iid = typeof(IAudioMeterInformation).GUID;
                        object o;
                        d.Activate(ref iid, 1, IntPtr.Zero, out o);
                        meter = (IAudioMeterInformation)o;
                    }
                    finally { if (d != null) Marshal.ReleaseComObject(d); Marshal.ReleaseComObject(en); }
                }
                float p;
                if (meter.GetPeakValue(out p) == 0) return p;
                ReleaseMeter(); // (the mic went away: find the new default next time)
            }
            catch { ReleaseMeter(); }
            return 0;
        }

        public static void ReleaseMeter()
        {
            if (meter != null) try { Marshal.ReleaseComObject(meter); } catch { }
            meter = null;
        }
    }
}
