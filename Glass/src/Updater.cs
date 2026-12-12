// Silent updates: a new build is put next to Glass.exe as Glass.next.exe. Glass swaps it in by itself, and only
// while you can't see it happen: the PC is locked, or nobody has touched it for 10 minutes. Never while a game or
// another fullscreen app is in front, or while Spotlight / the Apps grid is open. The old build stays as
// Glass.previous.exe. (A running exe can be renamed, just not overwritten, so: rename, rename, start, quit.)
using System;
using System.Diagnostics;
using System.IO;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Glass
{
    public static class Updater
    {
        static bool locked;
        public static bool Locked { get { return locked; } } // (GpuMemory.Unseen: the same "nobody looking")

        public static void Start()
        {
            SystemEvents.SessionSwitch += (s, e) =>
            {
                if (e.Reason == SessionSwitchReason.SessionLock) locked = true;
                else if (e.Reason == SessionSwitchReason.SessionUnlock) locked = false;
            };
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
            t.Tick += (s, e) => Check();
            t.Start();
        }

        // Unseen = locked, or 10+ minutes without keyboard/mouse; and never over a game or fullscreen app
        public static bool Quiet(bool isLocked, double idleSeconds, bool gameActive, bool busy)
        {
            return !gameActive && !busy && (isLocked || idleSeconds >= 600);
        }

        // --shot self-check for Quiet
        public static string SelfCheck()
        {
            bool ok = Quiet(true, 0, false, false) && Quiet(false, 601, false, false) && !Quiet(false, 120, false, false)
                && !Quiet(true, 9999, true, false) && !Quiet(false, 9999, true, false) && !Quiet(false, 9999, false, true);
            return (ok ? "PASS" : "FAIL") + " silent update check: swaps only when locked or idle 10 min, never during a game";
        }

        static readonly string Exe = Process.GetCurrentProcess().MainModule.FileName; // (read once: it lists every loaded module)

        // A new build is queued (Settings > About offers to put it in now)
        public static bool Waiting { get { return File.Exists(Path.Combine(Path.GetDirectoryName(Exe), "Glass.next.exe")); } }
        public static void InstallNow() { Check(true); }

        static void Check() { Check(false); }
        static void Check(bool now)
        {
            string exe = Exe;
            string dir = Path.GetDirectoryName(exe), next = Path.Combine(dir, "Glass.next.exe"), prev = Path.Combine(dir, "Glass.previous.exe");
            if (!File.Exists(next) || (!now && !Quiet(locked, Native.IdleSeconds(), false, App.Busy || Media.Playing)) || Focus.GameInSession()) return;
            if (!Swap(exe, next, prev)) { Log.Write("update not applied (will try again): " + lastError); return; }
            try { Process.Start(exe, "--wait"); } // waits for this copy to close, then starts
            catch (Exception e) { Log.Write(e); Swap(exe, prev, next); return; } // couldn't start it: the running build back in place
            App.Quit(true); // not a real quit: quit stays 0, so if the new build dies before it's up, ModePicker starts Glass again
        }

        // exe -> old, incoming -> exe. On any failure everything is put back as it was and false is returned.
        static string lastError;

        public static bool Swap(string exe, string incoming, string old)
        {
            string suffix = ".swap-" + Guid.NewGuid().ToString("N");
            string runningBackup = exe + suffix, olderBackup = old + suffix;
            bool installed = false;
            try
            {
                File.Move(exe, runningBackup);
                File.Move(incoming, exe);
                installed = true;
                if (File.Exists(old)) File.Move(old, olderBackup);
                File.Move(runningBackup, old);
            }
            catch (Exception e)
            {
                lastError = e.Message;
                try
                {
                    if (installed) File.Move(exe, incoming);
                    if (File.Exists(runningBackup)) File.Move(runningBackup, exe);
                    if (File.Exists(olderBackup)) File.Move(olderBackup, old);
                }
                catch (Exception rollback) { lastError += "; rollback: " + rollback.Message; }
                return false;
            }
            try { File.Delete(olderBackup); }
            catch (Exception e) { Log.Write("could not remove the older update backup: " + e.Message); }
            return true;
        }

        // A build started by an update that crashes in its first minute: the previous build goes back and starts
        // (the broken one is kept as Glass.failed.exe), so a bad update never leaves you without Glass
        public static void RollBack()
        {
            try
            {
                string exe = Process.GetCurrentProcess().MainModule.FileName, dir = Path.GetDirectoryName(exe);
                string prev = Path.Combine(dir, "Glass.previous.exe"), failed = Path.Combine(dir, "Glass.failed.exe");
                if (!File.Exists(prev)) return;
                if (Swap(exe, prev, failed)) Process.Start(exe, "--wait");
            }
            catch (Exception e) { Log.Write(e); }
        }

        // --shot self-check for Swap on throwaway files: a normal swap, and one where the new file is locked
        public static string SwapCheck()
        {
            string dir = Path.Combine(Path.GetTempPath(), "glass-swap-check-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(dir);
                string exe = Path.Combine(dir, "a.exe"), next = Path.Combine(dir, "a.next.exe"), prev = Path.Combine(dir, "a.previous.exe");
                File.WriteAllText(exe, "old"); File.WriteAllText(next, "new"); File.WriteAllText(prev, "older");
                bool ok = Swap(exe, next, prev) && File.ReadAllText(exe) == "new" && File.ReadAllText(prev) == "old" && !File.Exists(next);
                File.WriteAllText(next, "newer");
                using (new FileStream(next, FileMode.Open, FileAccess.Read, FileShare.None)) // still being copied
                    ok &= !Swap(exe, next, prev);
                ok &= File.ReadAllText(exe) == "new" && File.Exists(next) && File.ReadAllText(prev) == "old";
                return (ok ? "PASS" : "FAIL") + " update swap check: a locked build preserves both current and previous versions";
            }
            catch (Exception e) { return "FAIL update swap check: " + e.Message; }
            finally { try { Directory.Delete(dir, true); } catch { } }
        }
    }
}
