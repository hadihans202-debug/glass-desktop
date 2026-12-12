// IconWorker: app icons read on background threads (a cold read is 60-280 ms each on the shell: on the UI thread the
// Apps grid froze in bursts while it filled in). The cache is static, so a reopened Apps grid fills at once.
using System;
using System.Collections.Generic;
using System.Threading;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    public static class IconWorker
    {
        class Job { public string Key, Name; public int Px; public List<Action<ImageSource>> Done = new List<Action<ImageSource>>(); }
        static readonly Dictionary<string, ImageSource> cache = new Dictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase); // UI thread only
        static readonly Dictionary<string, Job> pending = new Dictionary<string, Job>(StringComparer.OrdinalIgnoreCase);               // UI thread only
        static readonly Queue<Job> queue = new Queue<Job>();                                                                          // under its own lock
        static int workers;
        const int MaxWorkers = 3, MaxCached = 400;
        const long MaxBytes = 16L << 20; // 79 Apps-grid icons at 144 px are 6.5 MB; 16 MB holds ~190 before it empties
        static long cachedBytes;
        static DateTime lastUse = DateTime.UtcNow;
        static DispatcherTimer idle;

        // Not asked for in 10 minutes (the Apps grid, Spotlight and Mission Control all come here): the pictures go, memory with them
        static void WatchIdle()
        {
            if (idle != null) return;
            idle = new DispatcherTimer { Interval = TimeSpan.FromMinutes(2) };
            idle.Tick += (s, e) => { if (DateTime.UtcNow - lastUse > TimeSpan.FromMinutes(10) && cache.Count > 0) { cache.Clear(); cachedBytes = 0; } };
            idle.Start();
        }

        // The icon for a file, folder or "shell:AppsFolder\<id>" at px pixels: done(icon) runs on the UI thread, at once when it is
        // cached, otherwise once a background thread has read it (null if Windows has none). done may be null (just warms the cache).
        public static void Get(string name, int px, Action<ImageSource> done)
        {
            if (string.IsNullOrEmpty(name)) { if (done != null) done(null); return; }
            string key = name + "|" + px;
            lastUse = DateTime.UtcNow;
            WatchIdle();
            ImageSource hit;
            if (cache.TryGetValue(key, out hit)) { if (done != null) done(hit); return; }
            Job job;
            if (pending.TryGetValue(key, out job)) { if (done != null) job.Done.Add(done); return; }
            job = new Job { Key = key, Name = name, Px = px };
            if (done != null) job.Done.Add(done);
            pending[key] = job;
            bool start;
            lock (queue) { queue.Enqueue(job); start = workers < MaxWorkers; if (start) workers++; }
            if (start)
            {
                Dispatcher ui = Dispatcher.CurrentDispatcher;
                var t = new Thread(() => Work(ui)) { IsBackground = true, Priority = ThreadPriority.BelowNormal, Name = "icons" };
                t.SetApartmentState(ApartmentState.STA); // (the shell's icon factory)
                t.Start();
            }
        }

        static void Work(Dispatcher ui)
        {
            while (true)
            {
                Job job;
                lock (queue) { if (queue.Count == 0) { workers--; return; } job = queue.Dequeue(); }
                ImageSource img = null;
                try { img = Icons.Load(job.Name, job.Px); } catch { }
                ui.BeginInvoke(DispatcherPriority.Background, new Action(() =>
                {
                    pending.Remove(job.Key);
                    var bmp = img as BitmapSource;
                    long size = bmp != null ? (long)bmp.PixelWidth * bmp.PixelHeight * 4 : 0;
                    if (cache.Count >= MaxCached || cachedBytes + size > MaxBytes) { cache.Clear(); cachedBytes = 0; } // (a changed app list would otherwise pile up old ones)
                    cache[job.Key] = img;
                    cachedBytes += size;
                    foreach (Action<ImageSource> d in job.Done) { try { d(img); } catch (Exception e) { Log.Write(e); } }
                }));
            }
        }
    }
}
