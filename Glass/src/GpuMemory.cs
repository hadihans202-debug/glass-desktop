// Graphics memory: what Glass's GPU drawing keeps once the Apps grid or Mission Control has closed (WPF's Direct3D device
// and the AMD driver's surface pool: 110-150 MB of private commit, barely resident; nothing on the NVIDIA GPU). Read from the
// "GPU Process Memory" counters (shared = system RAM the GPU uses, dedicated = the GPU's own) and private bytes.
// Measured with --perf (GLASS-PLAN.md, 12-12 animations): compacting the heaps, CPU drawing for a while (process-wide and per
// window) and drawing extra frames free none of it; WPF keeps the pool until the process ends. So the real release is a lean
// restart: at once from Settings, or the moment a game starts (quiet: the bar and dock come back only once the game is gone,
// nothing takes the focus; App.Restart(true) and Core's start-up).
using System;
using System.Diagnostics;
using System.Linq;

namespace Glass
{
    public static class GpuMemory
    {
        public static bool Used; // the Apps grid or Mission Control opened in this run of Glass: the pool is there
        static bool tried; // (once: if the restart couldn't start, not again every 2 s)

        // Per GPU (its adapter id, no names), for --perf: shared = system RAM the GPU uses, dedicated = the GPU's own
        public static string Detail()
        {
            try
            {
                string tag = "pid_" + Process.GetCurrentProcess().Id + "_";
                return string.Join("; ", new PerformanceCounterCategory("GPU Process Memory").GetInstanceNames().Where(i => i.StartsWith(tag, StringComparison.Ordinal)).OrderBy(i => i).Select(inst =>
                {
                    using (var s = new PerformanceCounter("GPU Process Memory", "Shared Usage", inst, true))
                    using (var d = new PerformanceCounter("GPU Process Memory", "Dedicated Usage", inst, true))
                        return string.Format("{0}: shared {1:F0} MB, dedicated {2:F0} MB", inst.Substring(tag.Length), s.RawValue / 1048576.0, d.RawValue / 1048576.0);
                }));
            }
            catch (Exception e) { return "counters unavailable (" + e.GetType().Name + ")"; }
        }

        static double PrivateMB() { try { using (var p = Process.GetCurrentProcess()) return p.PrivateMemorySize64 / 1048576.0; } catch { return 0; } }

        // For the Settings row (fast: no counters on the UI thread)
        public static string Summary()
        {
            string freed = Settings.Get("gfx_freed", "");
            return string.Format("Glass now: {0:F0} MB private", PrivateMB()) + (freed.Length > 0 ? ". Last time: " + freed : "") + ". Restarts Glass (a few seconds)";
        }

        // At once (Settings): the number before is kept, the restarted Glass measures after (see Tick)
        public static void FreeNow() { Remember("now"); App.Restart(); }

        static void Remember(string why)
        {
            Settings.Set("gfx_before", ((int)PrivateMB()).ToString());
            Log.Write("graphics memory: restarting to free it (" + why + ")");
        }

        // Every 2 s and on each foreground change (Core's game check): a game starting frees the pool at once, by a quiet
        // restart. Only when the pool is there (the grid or Mission Control opened in this run): the restarted Glass hasn't
        // opened them, so it never restarts twice for one game.
        static readonly DateTime started = DateTime.UtcNow;
        public static void Tick(bool gaming)
        {
            if (gaming) Dropdown.FreeWarm(); // (the hidden warm panels, Control Center and Notification Center, go with a game: their GPU memory too)
            if (!gaming && (DateTime.UtcNow - started).TotalSeconds > 30 && Settings.Get("gfx_before", "").Length > 0) Measured();
            if (!gaming || !Used || tried || !Settings.On("gfx_free_game", true) || !Glass.Focus.Gaming() || !Glass.Focus.Fullscreen()) return; // (a game, and fullscreen: the restarted Glass holds the bar and Dock back only then; a windowed game waits for the 2 s check once it goes fullscreen)
            tried = true;
            Remember("a game started");
            App.Restart(true);
        }

        // Nobody looking (the screen off, locked, or 10 min without keyboard or mouse; never with a game, playing media or work under way, as
        // Updater): the pool goes by a restart too, once. From Core's 2-minute tick (it waited for a game before: ~125 MB held)
        public static void Unseen()
        {
            if (!Used || tried || !Settings.On("gfx_free_game", true) || Glass.Focus.GameInSession()) return;
            bool unseen = !Spectrum.ScreenIsOn || Updater.Quiet(Updater.Locked, Native.IdleSeconds(), false, Media.Playing); // (the screen off, or locked / idle)
            if (App.Busy || !unseen) return;
            tried = true;
            Remember("nobody looking");
            App.Restart();
        }

        // The restarted Glass, 30 s in: how much the restart gave back
        static void Measured()
        {
            double before;
            double.TryParse(Settings.Get("gfx_before", ""), out before);
            Settings.Set("gfx_before", "");
            double after = PrivateMB();
            string r = string.Format("freed {0:F0} MB ({1:F0} → {2:F0} MB private)", Math.Max(0, before - after), before, after);
            Settings.Set("gfx_freed", r);
            Log.Write("graphics memory: " + r);
        }
    }
}
