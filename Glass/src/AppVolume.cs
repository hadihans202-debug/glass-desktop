// Per-app volume for the Sound menu (like EarTrumpet): the current output's audio sessions, one entry per program
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;

namespace Glass
{
    public static partial class Volume
    {
        [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioSessionManager2 { void _GetAudioSessionControl(); void _GetSimpleAudioVolume(); void GetSessionEnumerator(out IAudioSessionEnumerator list); }
        [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioSessionEnumerator { void GetCount(out int n); void GetSession(int i, [MarshalAs(UnmanagedType.IUnknown)] out object session); }
        [ComImport, Guid("bfb7ff88-7239-4fc9-8fa2-07c950be9c6d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioSessionControl2
        {
            void GetState(out int state);
            void _GetDisplayName(); void _SetDisplayName(); void _GetIconPath(); void _SetIconPath(); void _GetGroupingParam(); void _SetGroupingParam();
            void _RegisterNotification(); void _UnregisterNotification(); void _GetSessionIdentifier(); void _GetSessionInstanceIdentifier();
            void GetProcessId(out int pid);
            [PreserveSig] int IsSystemSoundsSession(); // S_OK = yes
        }
        [ComImport, Guid("87CE5498-68D6-44E5-9215-6DA47EF883D8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        internal interface ISimpleAudioVolume
        {
            void SetMasterVolume(float level, ref Guid context);
            void GetMasterVolume(out float level);
            void SetMute(bool mute, ref Guid context);
            void GetMute(out bool mute);
        }

        // One program's sessions (Chrome has several); a change goes to all of them
        public class AppAudio
        {
            public string Name, Path; // Path null = System sounds
            internal readonly List<ISimpleAudioVolume> Parts = new List<ISimpleAudioVolume>();

            // (a session can end while its slider is open: those errors are ignored)
            public double Level
            {
                get { float l = 0; try { Parts[0].GetMasterVolume(out l); } catch { } return l; }
                set { Guid g = Guid.Empty; foreach (ISimpleAudioVolume p in Parts) try { p.SetMasterVolume((float)Math.Max(0, Math.Min(1, value)), ref g); } catch { } }
            }

            public bool Muted
            {
                get { bool m = false; try { Parts[0].GetMute(out m); } catch { } return m; }
                set { Guid g = Guid.Empty; foreach (ISimpleAudioVolume p in Parts) try { p.SetMute(value, ref g); } catch { } }
            }
        }

        static readonly List<object> held = new List<object>(); // sessions behind the last Apps() list

        // Programs with a live sound session on the current output, by name, System sounds last. Frees the previous list.
        // A better name for a process Glass runs itself (FRIDAY's voice helper is a Python program); null: its own name
        public static Func<int, string> Label;

        public static List<AppAudio> Apps() { ReleaseApps(); return Read(true); }

        // The same list, owned by the caller (read on a pool thread; free it with Release once no row uses it)
        public static List<AppAudio> ReadApps() { return Read(false); }
        public static void Release(List<AppAudio> list)
        {
            if (list == null) return;
            foreach (AppAudio a in list) foreach (ISimpleAudioVolume p in a.Parts) try { Marshal.ReleaseComObject(p); } catch { }
        }

        static List<AppAudio> Read(bool track)
        {
            var apps = new Dictionary<string, AppAudio>(StringComparer.OrdinalIgnoreCase);
            var en = NewEnumerator();
            IMMDevice d = null; IAudioSessionManager2 mgr = null; IAudioSessionEnumerator list = null;
            try
            {
                if (en.GetDefaultAudioEndpoint(0, 1, out d) != 0 || d == null) return new List<AppAudio>(); // render, multimedia
                Guid iid = typeof(IAudioSessionManager2).GUID;
                object o;
                d.Activate(ref iid, 1, IntPtr.Zero, out o);
                mgr = (IAudioSessionManager2)o;
                mgr.GetSessionEnumerator(out list);
                int n;
                list.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    object s = null;
                    bool keep = false;
                    try
                    {
                        list.GetSession(i, out s);
                        var c = (IAudioSessionControl2)s;
                        int state, pid;
                        c.GetState(out state);
                        if (state == 2) continue; // expired
                        c.GetProcessId(out pid);
                        bool system = c.IsSystemSoundsSession() == 0;
                        string path = system ? null : Native.ProcessPath(pid);
                        if (!system && path == null) continue; // its program has quit
                        AppAudio a;
                        string label = system || Label == null ? null : Label(pid);
                        string key = label != null ? "*" + label : path ?? ""; // (not lumped in with other programs of the same exe)
                        if (!apps.TryGetValue(key, out a)) apps[key] = a = new AppAudio { Name = label ?? (system ? "System sounds" : NameOf(path)), Path = path };
                        a.Parts.Add((ISimpleAudioVolume)s);
                        keep = true;
                    }
                    catch (Exception e) { Log.Write(e); }
                    finally { if (keep) { if (track) held.Add(s); } else if (s != null) Marshal.ReleaseComObject(s); }
                }
            }
            catch (Exception e) { Log.Write(e); }
            finally
            {
                if (list != null) Marshal.ReleaseComObject(list);
                if (mgr != null) Marshal.ReleaseComObject(mgr);
                if (d != null) Marshal.ReleaseComObject(d);
                Marshal.ReleaseComObject(en);
            }
            return apps.Values.OrderBy(a => a.Path == null).ThenBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
        }

        // Programs recording from any microphone right now (an active capture session), for the orange privacy dot:
        // Windows' privacy registry doesn't update on this Windows build
        public static List<string> Recording()
        {
            return Capture().Where(c => !c.Value).Select(c => { string path = Native.ProcessPath(c.Key); return path != null ? NameOf(path) : "An app"; }).Distinct().ToList();
        }

        // Who is recording right now: (pid, on a muted mic). The privacy dot and the call pill both ask every 2 s (each on a
        // worker thread): one read of the sessions serves both
        static List<KeyValuePair<int, bool>> capture;
        static DateTime captureAt;
        static readonly object captureLock = new object();
        internal static List<KeyValuePair<int, bool>> Capture()
        {
            lock (captureLock)
            {
                if (capture != null && (DateTime.UtcNow - captureAt).TotalSeconds < 1.5) return capture;
                var found = new List<KeyValuePair<int, bool>>();
                var en = NewEnumerator();
                IMMDeviceCollection all = null;
                try
                {
                    en.EnumAudioEndpoints(1, 1, out all); // capture, DEVICE_STATE_ACTIVE
                    int n;
                    all.GetCount(out n);
                    for (int i = 0; i < n; i++)
                    {
                        IMMDevice d = null; IAudioSessionManager2 mgr = null; IAudioSessionEnumerator list = null;
                        try
                        {
                            all.Item(i, out d);
                            var ev = EndpointVolume(d);
                            bool silent = false;
                            if (ev != null) { try { ev.GetMute(out silent); } finally { Marshal.ReleaseComObject(ev); } }
                            Guid iid = typeof(IAudioSessionManager2).GUID;
                            object o;
                            d.Activate(ref iid, 1, IntPtr.Zero, out o);
                            mgr = (IAudioSessionManager2)o;
                            mgr.GetSessionEnumerator(out list);
                            int m;
                            list.GetCount(out m);
                            for (int k = 0; k < m; k++)
                            {
                                object s = null;
                                try
                                {
                                    list.GetSession(k, out s);
                                    var c = (IAudioSessionControl2)s;
                                    int state, pid;
                                    c.GetState(out state);
                                    if (state != 1) continue; // AudioSessionStateActive: recording now
                                    c.GetProcessId(out pid);
                                    found.Add(new KeyValuePair<int, bool>(pid, silent));
                                }
                                finally { if (s != null) Marshal.ReleaseComObject(s); }
                            }
                        }
                        catch (Exception e) { Log.Write("mic sessions: " + e.Message); }
                        finally
                        {
                            if (list != null) Marshal.ReleaseComObject(list);
                            if (mgr != null) Marshal.ReleaseComObject(mgr);
                            if (d != null) Marshal.ReleaseComObject(d);
                        }
                    }
                }
                catch (Exception e) { Log.Write("mic sessions: " + e.Message); }
                finally
                {
                    if (all != null) Marshal.ReleaseComObject(all);
                    Marshal.ReleaseComObject(en);
                }
                capture = found;
                captureAt = DateTime.UtcNow;
                return found;
            }
        }

        public static void ReleaseApps()
        {
            foreach (object o in held) try { Marshal.ReleaseComObject(o); } catch { }
            held.Clear();
        }

        // "Google Chrome" from the exe's description, else the file name (read once per exe: the dot asks every 2 s)
        static readonly Dictionary<string, string> names = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        static string NameOf(string path)
        {
            lock (names)
            {
                string got;
                if (names.TryGetValue(path, out got)) return got;
                got = null;
                try { string s = FileVersionInfo.GetVersionInfo(path).FileDescription; if (!string.IsNullOrWhiteSpace(s)) got = s.Trim(); } catch { }
                if (got == null) got = System.IO.Path.GetFileNameWithoutExtension(path);
                if (names.Count > 100) names.Clear();
                names[path] = got;
                return got;
            }
        }
    }
}
