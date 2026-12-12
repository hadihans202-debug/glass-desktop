// The call's sound levels for the Now Bar's call waves: the call app's own output (them) and the communications mic (you),
// 0-1 peaks. Read on a background thread of its own (never the UI thread), only while the call shows, at the live frame rate;
// the app's sessions are looked up again every 2 s (it can open new ones). Nothing is recorded or logged: peaks only.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;

namespace Glass
{
    public static partial class Volume
    {
        // run(true) starts sampling: got(them, you) on the UI thread each frame; run(false) stops it
        public static Action<bool> CallMeter(Func<string> exe, Func<bool> muted, Action<float, float> got)
        {
            Thread worker = null;
            var stop = new ManualResetEvent(false);
            var ui = App.Wpf.Dispatcher;
            return on =>
            {
                if (worker != null) { stop.Set(); worker = null; }
                if (!on) return;
                stop = new ManualResetEvent(false);
                var mine = stop;
                string path = exe();
                worker = new Thread(() => Sample(path, muted, got, ui, mine)) { IsBackground = true, Name = "call meter" };
                worker.SetApartmentState(ApartmentState.MTA);
                worker.Start();
            };
        }

        static void Sample(string exe, Func<bool> muted, Action<float, float> got, System.Windows.Threading.Dispatcher ui, ManualResetEvent stop)
        {
            var theirs = new List<IAudioMeterInformation>();
            IAudioMeterInformation mic = null;
            DateTime found = DateTime.MinValue;
            int busy = 0; // (frames the UI hasn't taken yet: never more than one waiting)
            try
            {
                while (!stop.WaitOne(1000 / Math.Max(10, Motion.LiveFps)))
                {
                    if ((DateTime.UtcNow - found).TotalSeconds >= 2)
                    {
                        found = DateTime.UtcNow;
                        Release(theirs); theirs = Sessions(exe);
                        if (mic == null) mic = Endpoint(1);
                    }
                    float them = 0, you = 0, p;
                    foreach (var m in theirs) if (m.GetPeakValue(out p) == 0 && p > them) them = p;
                    if (mic != null && !muted() && mic.GetPeakValue(out p) == 0) you = p;
                    if (Interlocked.CompareExchange(ref busy, 1, 0) != 0) continue;
                    ui.BeginInvoke(new Action(() => { busy = 0; got(them, you); }));
                }
            }
            catch (Exception e) { Log.Write("call meter: " + e.GetType().Name); }
            finally { Release(theirs); if (mic != null) Marshal.ReleaseComObject(mic); }
        }

        static void Release(List<IAudioMeterInformation> l) { foreach (var m in l) try { Marshal.ReleaseComObject(m); } catch { } l.Clear(); }

        // The default communications endpoint's meter (flow 0 = what you hear, 1 = the mic)
        static IAudioMeterInformation Endpoint(int flow)
        {
            var en = NewEnumerator();
            IMMDevice d = null;
            try
            {
                if (en.GetDefaultAudioEndpoint(flow, 2, out d) != 0 || d == null) return null;
                Guid iid = typeof(IAudioMeterInformation).GUID;
                object o;
                d.Activate(ref iid, 1, IntPtr.Zero, out o);
                return (IAudioMeterInformation)o;
            }
            catch { return null; }
            finally { if (d != null) Marshal.ReleaseComObject(d); Marshal.ReleaseComObject(en); }
        }

        // The call app's playing sessions on the communications output, as meters (a session answers for its own peak)
        static List<IAudioMeterInformation> Sessions(string exe)
        {
            var found = new List<IAudioMeterInformation>();
            if (string.IsNullOrEmpty(exe)) return found;
            var en = NewEnumerator();
            IMMDevice d = null; IAudioSessionManager2 mgr = null; IAudioSessionEnumerator list = null;
            try
            {
                if (en.GetDefaultAudioEndpoint(0, 2, out d) != 0 || d == null) return found;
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
                        if (!string.Equals(Native.ProcessPath(pid), exe, StringComparison.OrdinalIgnoreCase)) continue;
                        found.Add((IAudioMeterInformation)s);
                        keep = true;
                    }
                    catch { }
                    finally { if (!keep && s != null) Marshal.ReleaseComObject(s); }
                }
            }
            catch { }
            finally
            {
                if (list != null) Marshal.ReleaseComObject(list);
                if (mgr != null) Marshal.ReleaseComObject(mgr);
                if (d != null) Marshal.ReleaseComObject(d);
                Marshal.ReleaseComObject(en);
            }
            return found;
        }
    }
}
