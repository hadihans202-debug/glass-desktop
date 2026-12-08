// Freeze guard: a background thread pings the UI thread every 2 s. If it hasn't answered for 20 s, Glass writes why
// to glass-errors.log, gives Windows its taskbar and banners back (without the hung UI thread), starts a fresh copy
// ("--restart --hung": it waits for this one's mutex) and ends this one. A sleep/resume shows up as a long gap in
// the watchdog's own loop and is never taken for a freeze.
using System;
using System.Diagnostics;
using System.Threading;
using System.Windows.Threading;

namespace Glass
{
    public static class Watchdog
    {
        public const double Limit = 20, Every = 2, ResumeGap = 10; // seconds
        static volatile bool stopped;
        static long answered; // Stopwatch ticks of the UI thread's last answer
        static int pending;   // 1 while a ping is queued and not yet answered (no pile of pings behind a hang)
        public static bool AfterHang; // this copy was started by the watchdog

        // Pure decision: the UI thread last answered at lastAnswer, it's now now (seconds on one clock), and the
        // watchdog's own previous loop was loopGap seconds ago. A gap far longer than its 2 s sleep = the PC slept
        // (or everything was starved): never a restart then; the caller starts counting again.
        public static bool ShouldRestart(double lastAnswer, double now, double loopGap)
        {
            return loopGap < ResumeGap && now - lastAnswer >= Limit;
        }

        public static string SelfCheck()
        {
            bool ok = !ShouldRestart(100, 105, 2) && !ShouldRestart(100, 119.9, 2) && ShouldRestart(100, 120, 2) && ShouldRestart(100, 300, 2.5)
                && !ShouldRestart(100, 300, 180) && !ShouldRestart(100, 130, ResumeGap) && !ShouldRestart(100, 100, 0);
            return (ok ? "PASS" : "FAIL") + " freeze guard: restarts after 20 s without an answer, never right after sleep";
        }

        public static void Start(Dispatcher ui)
        {
            if (Debugger.IsAttached) return; // (a breakpoint isn't a freeze)
            answered = Stopwatch.GetTimestamp();
            new Thread(() => Loop(ui)) { IsBackground = true, Name = "Glass watchdog", Priority = ThreadPriority.AboveNormal }.Start();
        }

        public static void Stop() { stopped = true; } // quitting / updating: the UI thread stops answering on purpose

        static double Seconds(long ticks) { return (double)ticks / Stopwatch.Frequency; }

        static void Loop(Dispatcher ui)
        {
            Action answer = () => { Interlocked.Exchange(ref answered, Stopwatch.GetTimestamp()); Interlocked.Exchange(ref pending, 0); };
            long last = Stopwatch.GetTimestamp();
            while (!stopped)
            {
                Thread.Sleep(TimeSpan.FromSeconds(Every));
                if (stopped || ui.HasShutdownStarted) return;
                long now = Stopwatch.GetTimestamp();
                double gap = Seconds(now - last);
                last = now;
                if (gap >= ResumeGap) { Interlocked.Exchange(ref answered, now); continue; } // just resumed: count again from here
                if (ShouldRestart(Seconds(Interlocked.Read(ref answered)), Seconds(now), gap)) { Hung(now, ui.Thread); return; }
                if (Interlocked.CompareExchange(ref pending, 1, 0) == 0) ui.BeginInvoke(DispatcherPriority.Send, answer);
            }
        }

        // Where the hung UI thread is (method names only): suspended for a moment on a helper thread, given up after 3 s
        static string UiStack(Thread ui)
        {
            string s = null;
            var t = new Thread(() =>
            {
#pragma warning disable 618 // (Suspend / StackTrace(Thread): obsolete, still the only way to read another thread's stack in .NET 4)
                try { ui.Suspend(); try { s = new StackTrace(ui, false).ToString(); } finally { ui.Resume(); } }
                catch (Exception e) { s = "(no stack: " + e.Message + ")"; }
#pragma warning restore 618
            }) { IsBackground = true };
            t.Start();
            return t.Join(3000) ? s : "(no stack: timed out)";
        }

        static void Hung(long now, Thread ui)
        {
            if (stopped) return;
            double silent = Seconds(now - Interlocked.Read(ref answered));
            Log.Write("freeze guard: the UI thread was in:\r\n" + UiStack(ui));
            string exe = null;
            try { exe = Process.GetCurrentProcess().MainModule.FileName; } catch { }
            if (AfterHang && (DateTime.Now - Process.GetCurrentProcess().StartTime).TotalMinutes < 5)
            {
                // Hung again right after a watchdog restart: no restart loop. Left to ModePicker (quit=0 = it died).
                Log.Write("freeze guard: the UI thread hasn't answered for " + silent.ToString("0") + " s, again soon after a restart; ending Glass without a restart");
                exe = null;
            }
            else Log.Write("freeze guard: the UI thread hasn't answered for " + silent.ToString("0") + " s; restarting Glass");
            // Windows' taskbar and banners back, as Quit would: both work without the UI thread. On a helper thread with
            // a time limit, in case the hung thread holds what they need (the settings file lock)
            var cleanup = new Thread(() =>
            {
                try { Taskbar.Restore(); } catch (Exception e) { Log.Write(e); }
                try { Notify.Stop(); } catch (Exception e) { Log.Write(e); }
                try { Hud.Unblank(); } catch (Exception e) { Log.Write(e); }
            }) { IsBackground = true };
            cleanup.Start();
            if (!cleanup.Join(5000)) Log.Write("freeze guard: the taskbar / banner restore didn't finish within 5 s");
            if (exe != null)
                try { Process.Start(exe, "--restart --hung"); } catch (Exception e) { Log.Write(e); }
            Process.GetCurrentProcess().Kill(); // not Environment.Exit: its shutdown handlers would wait on the hung UI thread
        }
    }
}
