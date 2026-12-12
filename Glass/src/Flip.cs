// FLIP for a menu's rows or tiles (Notification Center, the Widgets gallery): Places() before a change; after it, Glide()
// lays the change out once and moves each item (keyed by its Tag) from where it was to its new place with a transform (no
// layout per frame); new items fade in, and with `grow` also grow from 0.9.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace Glass
{
    static class Flip
    {
        public static Dictionary<object, Point> Places(FrameworkElement root, IEnumerable<FrameworkElement> items)
        {
            var at = new Dictionary<object, Point>();
            if (root != null && root.IsLoaded) foreach (FrameworkElement e in items) at[e.Tag] = e.TranslatePoint(new Point(0, 0), root); // (a slide still running: where it's seen)
            return at;
        }

        public static void Glide(FrameworkElement root, IEnumerable<FrameworkElement> items, Dictionary<object, Point> before, int ms, bool grow)
        {
            var list = items.ToList();
            foreach (FrameworkElement e in list) if (e.RenderTransform is TranslateTransform || e.RenderTransform is ScaleTransform) e.RenderTransform = null;
            root.UpdateLayout(); // the new layout, once
            var ease = Motion.Smooth(ms);
            foreach (FrameworkElement e in list)
            {
                FrameworkElement t = e;
                Point was;
                if (before.TryGetValue(t.Tag, out was))
                {
                    Vector dv = was - t.TranslatePoint(new Point(0, 0), root);
                    if (dv.Length < 0.5) continue;
                    var move = new TranslateTransform(dv.X, dv.Y);
                    t.RenderTransform = move;
                    var ax = new DoubleAnimation(dv.X, 0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                    var ay = new DoubleAnimation(dv.Y, 0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                    ay.Completed += (s, x) => { if (t.RenderTransform == move) t.RenderTransform = null; };
                    SecondTick(() => { move.BeginAnimation(TranslateTransform.XProperty, ax); move.BeginAnimation(TranslateTransform.YProperty, ay); });
                    continue;
                }
                t.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(ms * 0.65)) { EasingFunction = Motion.Decelerate, FillBehavior = FillBehavior.Stop });
                if (!grow) continue;
                var scale = new ScaleTransform(0.9, 0.9);
                t.RenderTransformOrigin = new Point(0.5, 0.5);
                t.RenderTransform = scale;
                var g = new DoubleAnimation(0.9, 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
                g.Completed += (s, x) => { if (t.RenderTransform == scale) t.RenderTransform = null; };
                SecondTick(() => { scale.BeginAnimation(ScaleTransform.ScaleXProperty, g); scale.BeginAnimation(ScaleTransform.ScaleYProperty, g); });
            }
        }

        // Starts an animation on the 2nd frame after a change: the 1st is the render thread drawing the new layout (25-45 ms),
        // which would eat the start; the start state is already set, so that frame shows it. Same as the glass's ShapeTo
        public static void SecondTick(Action start)
        {
            int ticks = 0;
            EventHandler h = null;
            h = (s, e) => { if (++ticks < 2) return; CompositionTarget.Rendering -= h; try { start(); } catch (Exception ex) { Log.Write(ex); } };
            CompositionTarget.Rendering += h;
        }
    }
}
