// Eased wheel and touchpad scrolling for a menu's list (Notification Center, the Widgets gallery, long Wi-Fi lists): each
// notch moves a target and the list glides to it frame by frame, instead of WPF's 48 px jump per notch. Per frame only the
// offset moves (the content isn't re-measured, nothing is rebuilt). While it glides the list is one cached picture and takes
// no hover (cards sliding under a still pointer re-ran their hover fades and redrew the list); both come back 300 ms after
// it stops. At an end the wheel is left to the rubber band.
using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Glass
{
    static class SmoothScroll
    {
        const double PerNotch = 64; // px per wheel notch (WPF's own: 48)
        const double Tau = 55;      // ms, the glide's time constant: 90% of the way in ~125 ms, eases out

        public static ScrollViewer Attach(ScrollViewer sv)
        {
            if (sv.Background == null) sv.Background = Brushes.Transparent; // (the wheel still lands on it while the list takes no hover)
            double target = 0, cur = 0;
            TimeSpan last = TimeSpan.Zero;
            bool running = false;
            EventHandler frame = null;
            var settle = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(300) };
            UIElement held = null; // the content while it glides (cached, no hover)
            settle.Tick += (s, e) => { settle.Stop(); if (held == null) return; held.CacheMode = null; held.IsHitTestVisible = true; held = null; };
            Action hold = () =>
            {
                settle.Stop();
                var c = sv.Content as UIElement;
                if (c == null || held == c || c.CacheMode != null) return; // (someone else's cache: left alone)
                held = c;
                c.CacheMode = new BitmapCache { RenderAtScale = 1, SnapsToDevicePixels = true };
                c.IsHitTestVisible = false;
            };
            frame = (s, e) =>
            {
                var r = e as RenderingEventArgs;
                TimeSpan now = r != null ? r.RenderingTime : TimeSpan.Zero;
                if (now == last && last != TimeSpan.Zero) return; // (Rendering can fire twice for one frame)
                double dt = last == TimeSpan.Zero ? 16.7 : Math.Min(50, (now - last).TotalMilliseconds);
                last = now;
                target = Math.Min(target, sv.ScrollableHeight); // (the list got shorter meanwhile)
                cur += (target - cur) * (1 - Math.Exp(-dt / Tau));
                if (Math.Abs(target - cur) < 0.5) cur = target;
                sv.ScrollToVerticalOffset(cur);
                if (cur == target) { CompositionTarget.Rendering -= frame; running = false; settle.Start(); }
            };
            // Moved by something else mid-glide (a warm Control Center hiding scrolls to the top, keys, focus): the glide gives way
            sv.ScrollChanged += (s, e) =>
            {
                if (!running || e.VerticalChange == 0 || Math.Abs(e.VerticalOffset - cur) <= 1) return;
                CompositionTarget.Rendering -= frame; running = false;
                cur = target = e.VerticalOffset;
                settle.Start();
            };
            sv.Unloaded += (s, e) => { if (running) { CompositionTarget.Rendering -= frame; running = false; } settle.Stop(); if (held != null) { held.CacheMode = null; held.IsHitTestVisible = true; held = null; } };
            sv.PreviewMouseWheel += (s, e) =>
            {
                if (e.Handled || sv.ScrollableHeight <= 0 || !Motion.On("menus")) return; // (animations off: WPF's own steps)
                for (var d = e.OriginalSource as DependencyObject; d != null && d != sv; d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d))
                {
                    if (d is PillSlider) return; // (a slider takes the wheel itself)
                    var inner = d as ScrollViewer;
                    if (inner != null && inner.ScrollableHeight > 0) return; // (a list inside the menu scrolls itself)
                }
                if (!running) cur = target = sv.VerticalOffset; // (it may have moved since: keys, focus)
                double to = Math.Max(0, Math.Min(sv.ScrollableHeight, target - e.Delta / 120.0 * PerNotch));
                if (to == target && !running) return; // at an end: the rubber band (iPhone style) has it
                target = to;
                e.Handled = true;
                hold();
                if (!running) { running = true; last = TimeSpan.Zero; CompositionTarget.Rendering += frame; }
            };
            return sv;
        }
    }
}
