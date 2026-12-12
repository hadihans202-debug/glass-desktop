// Windows' own thumbnails (pictures, videos, PDFs: whatever has a thumbnail handler) read on one background STA thread;
// done(picture) runs on the UI thread, null when the file has no thumbnail (the caller keeps its icon). Files that are only
// online (OneDrive) are skipped: reading their thumbnail would download them. A small cache, emptied after a minute unused.
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    static class Thumbs
    {
        class Job { public string Path, Key; public int Px; public List<Action<ImageSource>> Done = new List<Action<ImageSource>>(); }
        static readonly Dictionary<string, ImageSource> cache = new Dictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase); // UI thread
        static readonly Dictionary<string, Job> pending = new Dictionary<string, Job>(StringComparer.OrdinalIgnoreCase);              // UI thread
        static readonly Queue<Job> queue = new Queue<Job>();                                                                         // locked
        static bool working;
        static DispatcherTimer idle;
        static readonly Guid ImageFactoryId = new Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b");

        public static void Get(string path, int px, Action<ImageSource> done)
        {
            string key;
            try
            {
                if (((int)File.GetAttributes(path) & (0x1000 | 0x400000)) != 0) { done(null); return; } // offline / recall-on-access
                key = path + "|" + px + "|" + File.GetLastWriteTimeUtc(path).Ticks;
            }
            catch { done(null); return; }
            ImageSource hit;
            if (cache.TryGetValue(key, out hit)) { done(hit); return; }
            Job job;
            if (pending.TryGetValue(key, out job)) { job.Done.Add(done); return; }
            job = new Job { Path = path, Key = key, Px = px };
            job.Done.Add(done);
            pending[key] = job;
            if (idle == null) { idle = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) }; idle.Tick += (s, e) => { idle.Stop(); cache.Clear(); }; }
            idle.Stop(); idle.Start();
            bool start;
            lock (queue) { queue.Enqueue(job); start = !working; working = true; }
            if (!start) return;
            Dispatcher ui = Dispatcher.CurrentDispatcher;
            var t = new Thread(() => Work(ui)) { IsBackground = true, Priority = ThreadPriority.BelowNormal, Name = "thumbs" };
            t.SetApartmentState(ApartmentState.STA); // (the shell's image factory)
            t.Start();
        }

        static void Work(Dispatcher ui)
        {
            while (true)
            {
                Job job;
                lock (queue) { if (queue.Count == 0) { working = false; return; } job = queue.Dequeue(); }
                ImageSource img = Load(job.Path, job.Px);
                ui.BeginInvoke(DispatcherPriority.Background, new Action(() =>
                {
                    pending.Remove(job.Key);
                    if (job.Px <= 256) // (small ones only: a 1024 px one is megabytes, and the count cap doesn't see size)
                    {
                        if (cache.Count > 120) cache.Clear();
                        cache[job.Key] = img;
                    }
                    foreach (Action<ImageSource> d in job.Done) { try { d(img); } catch (Exception e) { Log.Write(e); } }
                }));
            }
        }

        // The thumbnail only (no icon fallback), at least px on its long side
        static ImageSource Load(string path, int px)
        {
            IShellItemImageFactory f = null;
            IntPtr hbm = IntPtr.Zero;
            try
            {
                Native.SHCreateItemFromParsingName(path, IntPtr.Zero, ImageFactoryId, out f);
                if (f == null || f.GetImage(new SIZE { cx = px, cy = px }, 0x8 | 0x1, out hbm) != 0 || hbm == IntPtr.Zero) return null; // THUMBNAILONLY | BIGGERSIZEOK
                var bm = new Native.BITMAP();
                Native.GetObject(hbm, Marshal.SizeOf(typeof(Native.BITMAP)), ref bm);
                int w = bm.bmWidth, h = Math.Abs(bm.bmHeight);
                if (w <= 0 || h <= 0) return null;
                var bi = new Native.BITMAPINFOHEADER { biSize = Marshal.SizeOf(typeof(Native.BITMAPINFOHEADER)), biWidth = w, biHeight = -h, biPlanes = 1, biBitCount = 32 };
                var bits = new byte[w * h * 4];
                IntPtr dc = Native.GetDC(IntPtr.Zero);
                try { Native.GetDIBits(dc, hbm, 0, h, bits, ref bi, 0); }
                finally { Native.ReleaseDC(IntPtr.Zero, dc); }
                bool alpha = false; // (photo and video thumbnails come with alpha 0 everywhere: drawn as see-through they'd vanish)
                for (int i = 3; i < bits.Length && !alpha; i += 4) alpha = bits[i] != 0;
                var src = BitmapSource.Create(w, h, 96, 96, alpha ? PixelFormats.Pbgra32 : PixelFormats.Bgr32, null, bits, w * 4);
                src.Freeze();
                return src;
            }
            catch { return null; }
            finally
            {
                if (hbm != IntPtr.Zero) Native.DeleteObject(hbm);
                if (f != null) Marshal.ReleaseComObject(f);
            }
        }
    }
}
