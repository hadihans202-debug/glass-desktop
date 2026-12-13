// Music visualizer data: a copy of what the speakers play (Windows' "loopback" capture of the default output, the
// standard Core Audio way; nothing is injected into any app), split into frequency bands with an FFT on its own
// thread. It only runs while something plays and the screen is on, and only while a visualizer is showing.
// Bands[] (0..1, low to high) is read by the bars at their own frame rate.
using System;
using System.Runtime.InteropServices;
using System.Threading;

namespace Glass
{
    public static class Spectrum
    {
        public const int Count = 12;
        public static readonly float[] Bands = new float[Count]; // smoothed band levels, written by the capture thread
        static Thread thread;
        static volatile int gen; // each capture run has its number; a run whose number is no longer current stops
        public static bool ScreenIsOn { get { return screenOn; } }
        static int users;          // visualizers showing right now
        static double top = -40; // the recent loudest band, dB (after the tilt): the bars' full height sits here (auto-level)
        const double Tilt = 3, Range = 24; // dB added per band going up (music's highs sit 20-30 dB under its bass); dB from empty to full
        static bool screenOn = true;

        // A visualizer appears / goes away; capture runs while at least one shows and music plays
        public static void Use(bool on) { users = Math.Max(0, users + (on ? 1 : -1)); Check(); }
        public static void ScreenOn(bool on) { screenOn = on; Check(); }

        [DllImport("user32.dll")] static extern IntPtr RegisterPowerSettingNotification(IntPtr h, ref Guid setting, int flags);

        // The screen going off/on (GUID_CONSOLE_DISPLAY_STATE) arrives at this window as WM_POWERBROADCAST
        public static void WatchScreen(IntPtr window)
        {
            Guid display = new Guid("6FE69556-704A-47A0-8F24-C28D936FDA47");
            RegisterPowerSettingNotification(window, ref display, 0);
            System.Windows.Interop.HwndSource.FromHwnd(window).AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool done) =>
            {
                if (msg == 0x218 && w.ToInt32() == 0x8013) ScreenOn(Marshal.ReadInt32(l, 20) != 0); // PBT_POWERSETTINGCHANGE: 0 = off
                return IntPtr.Zero;
            });
            Media.Changed += Check; // started / stopped playing
        }

        // Settings > Menu bar: off = Glass doesn't listen to the sound at all (the bars stay still)
        public static bool Allowed { get { return Settings.On("music_bars_sound", true); } }

        public static void Check()
        {
            bool want = users > 0 && screenOn && Media.Playing && Allowed;
            if (want && (thread == null || !thread.IsAlive)) { int g = ++gen; thread = new Thread(() => Loop(g)) { IsBackground = true, Name = "Glass spectrum" }; thread.Start(); }
            else if (!want && thread != null) { gen++; thread = null; Array.Clear(Bands, 0, Count); }
        }

        [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDeviceEnumerator { int EnumAudioEndpoints(int flow, int mask, out IntPtr devices); int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device); }
        [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IMMDevice { int Activate(ref Guid iid, int ctx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object iface); }
        [ComImport, Guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioClient
        {
            int Initialize(int shareMode, int flags, long bufferDuration, long periodicity, IntPtr format, IntPtr session);
            int GetBufferSize(out uint frames);
            int GetStreamLatency(out long latency);
            int GetCurrentPadding(out uint frames);
            int IsFormatSupported(int shareMode, IntPtr format, out IntPtr closest);
            int GetMixFormat(out IntPtr format);
            int GetDevicePeriod(out long def, out long min);
            int Start();
            int Stop();
            int Reset();
            int SetEventHandle(IntPtr h);
            int GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
        }
        [ComImport, Guid("C8ADBD64-E71E-48A0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IAudioCaptureClient
        {
            int GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong devicePos, out ulong qpcPos);
            int ReleaseBuffer(uint frames);
            int GetNextPacketSize(out uint frames);
        }

        const int N = 1024; // FFT size: ~21 ms of sound at 48 kHz

        // Captures until this run is no longer current; if the output device goes away (headphones plugged in or out)
        // the capture fails and starts again on the new default device
        static void Loop(int my)
        {
            bool logged = false;
            while (my == gen)
            {
                Capture(my, ref logged);
                if (my == gen) Thread.Sleep(1500);
            }
        }

        static void Capture(int my, ref bool logged)
        {
            IAudioClient client = null;
            IntPtr format = IntPtr.Zero;
            try
            {
                // (made from its class id: a second [ComImport] class for the same id, next to the volume code's, made .NET
                // mix the two up -> "cannot cast EnumeratorCom to EnumeratorCom" and the volume watcher stopped working)
                var en = (IMMDeviceEnumerator)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")));
                IMMDevice dev;
                if (en.GetDefaultAudioEndpoint(0, 1, out dev) != 0 || dev == null) return; // render, multimedia
                Guid iid = typeof(IAudioClient).GUID;
                object o;
                dev.Activate(ref iid, 1, IntPtr.Zero, out o);
                client = (IAudioClient)o;
                client.GetMixFormat(out format);
                int channels = Marshal.ReadInt16(format, 2), rate = Marshal.ReadInt32(format, 4), bits = Marshal.ReadInt16(format, 14);
                if (bits != 32) return; // shared-mode mix is 32-bit float in practice; anything else: no bars
                if (client.Initialize(0, 0x00020000, 2000000, 0, format, IntPtr.Zero) != 0) return; // shared, LOOPBACK, 200 ms buffer
                Guid cid = typeof(IAudioCaptureClient).GUID;
                object c;
                client.GetService(ref cid, out c);
                var capture = (IAudioCaptureClient)c;
                client.Start();
                var ring = new float[N];
                int filled = 0;
                var re = new double[N]; var im = new double[N]; var db = new double[Count];
                var raw = new float[Count];
                uint bufFrames;
                client.GetBufferSize(out bufFrames);
                var buf = new float[Math.Max(1u, bufFrames) * channels]; // one packet's samples (a packet never holds more than the buffer: 48000 * 8 was 1.5 MB)
                DateTime last = DateTime.UtcNow;
                while (my == gen)
                {
                    uint packet;
                    capture.GetNextPacketSize(out packet);
                    while (packet > 0 && my == gen)
                    {
                        IntPtr data; uint frames, flags; ulong a, b;
                        capture.GetBuffer(out data, out frames, out flags, out a, out b);
                        bool silent = (flags & 2) != 0; // AUDCLNT_BUFFERFLAGS_SILENT
                        int count = (int)Math.Min(frames * channels, buf.Length);
                        if (!silent) Marshal.Copy(data, buf, 0, count);
                        for (int f = 0; f < count / channels; f++)
                        {
                            float s = 0;
                            if (!silent) for (int ch = 0; ch < channels; ch++) s += buf[f * channels + ch];
                            ring[filled++ % N] = s / channels; // mono
                        }
                        capture.ReleaseBuffer(frames);
                        capture.GetNextPacketSize(out packet);
                    }
                    if ((DateTime.UtcNow - last).TotalMilliseconds >= 33 && filled >= N) // ~30 times a second
                    {
                        last = DateTime.UtcNow;
                        // Auto-level in dB: the loudest band of the last few seconds is full height, Range dB under it is empty. (It used
                        // -60..-6 dB as is: with the app's own volume down the mids and highs sat under -60 and never moved, only the bass bar did)
                        AnalyseDb(ring, filled, rate, re, im, db);
                        Levels(db, raw, ref top);
                        for (int i = 0; i < Count; i++)
                            Bands[i] = raw[i] > Bands[i] ? Bands[i] + (raw[i] - Bands[i]) * 0.6f : Bands[i] * 0.82f; // quick rise, soft fall
                    }
                    Thread.Sleep(10);
                }
                client.Stop();
            }
            catch (Exception e) { if (!logged) Log.Write("spectrum: " + e.Message); logged = true; } // (once per run, not every retry)
            finally
            {
                if (format != IntPtr.Zero) Marshal.FreeCoTaskMem(format);
                if (client != null) Marshal.ReleaseComObject(client);
                if (my == gen) Array.Clear(Bands, 0, Count); // (a newer run owns the bands otherwise)
            }
        }

        // Windowed FFT of the newest N samples, grouped into Count bands spaced like hearing (60 Hz .. 16 kHz)
        public static void Analyse(float[] ring, int filled, int rate, double[] re, double[] im, float[] bands)
        {
            var db = new double[Count];
            AnalyseDb(ring, filled, rate, re, im, db);
            for (int b = 0; b < Count; b++) bands[b] = (float)Math.Max(0, Math.Min(1, (db[b] + 60) / 54)); // -60 dB .. -6 dB -> 0 .. 1
        }

        // Band dB -> 0..1: tilted up Tilt dB a band, read against top (the recent loudest, falling ~2.4 dB a second so a quiet verse
        // after a loud chorus fills out again); silence (or next to it) is empty
        static void Levels(double[] db, float[] raw, ref double top)
        {
            double loud = -200;
            for (int i = 0; i < Count; i++) { db[i] += Tilt * i; loud = Math.Max(loud, db[i]); }
            top = Math.Max(Math.Max(loud, -75), top - 0.08);
            bool hush = loud < -85;
            for (int i = 0; i < Count; i++) raw[i] = hush ? 0 : (float)Math.Max(0, Math.Min(1, (db[i] - (top - Range)) / Range));
        }

        // Each band's loudest bin, in dB (~0 dB for a full-scale tone)
        public static void AnalyseDb(float[] ring, int filled, int rate, double[] re, double[] im, double[] db)
        {
            for (int i = 0; i < N; i++)
            {
                double w = 0.5 - 0.5 * Math.Cos(2 * Math.PI * i / (N - 1)); // Hann window
                re[i] = ring[(filled + i) % N] * w;
                im[i] = 0;
            }
            Fft(re, im);
            for (int b = 0; b < Count; b++)
            {
                double lo = 60 * Math.Pow(16000.0 / 60, (double)b / Count), hi = 60 * Math.Pow(16000.0 / 60, (double)(b + 1) / Count);
                int i0 = Math.Max(1, (int)(lo * N / rate)), i1 = Math.Max(i0 + 1, (int)(hi * N / rate));
                double peak = 0;
                for (int i = i0; i < i1 && i < N / 2; i++) peak = Math.Max(peak, Math.Sqrt(re[i] * re[i] + im[i] * im[i]));
                db[b] = 20 * Math.Log10(peak / (N / 4) + 1e-9);
            }
        }

        // In-place radix-2 FFT
        static void Fft(double[] re, double[] im)
        {
            int n = re.Length;
            for (int i = 1, j = 0; i < n; i++)
            {
                int bit = n >> 1;
                for (; (j & bit) != 0; bit >>= 1) j ^= bit;
                j ^= bit;
                if (i < j) { double t = re[i]; re[i] = re[j]; re[j] = t; t = im[i]; im[i] = im[j]; im[j] = t; }
            }
            for (int len = 2; len <= n; len <<= 1)
            {
                double ang = -2 * Math.PI / len, wr = Math.Cos(ang), wi = Math.Sin(ang);
                for (int i = 0; i < n; i += len)
                {
                    double cr = 1, ci = 0;
                    for (int k = 0; k < len / 2; k++)
                    {
                        int a = i + k, b = a + len / 2;
                        double xr = re[b] * cr - im[b] * ci, xi = re[b] * ci + im[b] * cr;
                        re[b] = re[a] - xr; im[b] = im[a] - xi; re[a] += xr; im[a] += xi;
                        double t = cr * wr - ci * wi; ci = cr * wi + ci * wr; cr = t;
                    }
                }
            }
        }

        // --shot self-check: a 1 kHz tone lights the band holding 1 kHz and not the lowest one
        public static string SelfCheck()
        {
            int rate = 48000;
            var ring = new float[N];
            for (int i = 0; i < N; i++) ring[i] = (float)(0.5 * Math.Sin(2 * Math.PI * 1000 * i / rate));
            var bands = new float[Count];
            Analyse(ring, N, rate, new double[N], new double[N], bands);
            int band = (int)(Count * Math.Log(1000 / 60.0) / Math.Log(16000.0 / 60));
            bool ok = bands[band] > 0.7 && bands[0] < 0.3;
            // Quiet music (45 dB under full scale, each octave ~5 dB softer: a song with the app's volume down): every band lights
            // (the old -60..-6 dB scale left the upper half at 0; the tilt evens out music's slope); silence stays empty
            var rnd = new Random(7); var phase = new double[40];
            for (int t = 0; t < 40; t++) phase[t] = rnd.NextDouble() * 6.28;
            for (int i = 0; i < N; i++)
            {
                double s = 0;
                for (int t = 0; t < 40; t++) { double f = 60 * Math.Pow(2, t * 8.0 / 40); s += Math.Pow(10, (-45 - 5 * t * 8.0 / 40) / 20) * Math.Sin(2 * Math.PI * f * i / rate + phase[t]); }
                ring[i] = (float)s;
            }
            var db = new double[Count]; var lv = new float[Count]; double top = -40;
            AnalyseDb(ring, N, rate, new double[N], new double[N], db);
            Levels(db, lv, ref top);
            bool quietOk = System.Linq.Enumerable.All(lv, v => v > 0.15);
            var none = new double[Count]; for (int i = 0; i < Count; i++) none[i] = -120;
            var still = new float[Count];
            Levels(none, still, ref top);
            bool hushOk = System.Linq.Enumerable.All(still, v => v == 0);
            ok = ok && quietOk && hushOk;
            return (ok ? "PASS" : "FAIL") + " spectrum check: 1 kHz tone -> band " + band + " = " + bands[band].ToString("0.00") + ", lowest = " + bands[0].ToString("0.00")
                + "; quiet music " + (quietOk ? "lights every band" : "leaves bands dark (" + string.Join(" ", System.Linq.Enumerable.Select(lv, v => v.ToString("0.00"))) + ")") + "; silence " + (hushOk ? "empty" : "NOT empty");
        }
    }
}
