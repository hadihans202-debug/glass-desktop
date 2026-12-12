// Glass's animations in one place: the shared tokens, the owner's picked look per animation, and the switches in Settings
// (each animation: on/off + Slower / Normal / Faster, in its own area's page and on the Animations overview; one key each;
// where the owner picked two looks, a Style choice 1st / 2nd too: Motion.Style(id)).
//
// TOKENS (ModePicker copies these numbers so both apps move alike)
// | Token                  | Value                         | Used by                                          |
// |------------------------|-------------------------------|--------------------------------------------------|
// | Standard               | cubic-bezier 0.2, 0, 0, 1     | menus open, Spotlight, Island grows             |
// | Decelerate             | 0, 0, 0, 1                    | press down, ring pulse, Apps grid stagger, waves |
// | Accelerate             | 0.3, 0, 1, 1                  | closes (menus, Spotlight, banner out, morph out) |
// | Emphasized-decelerate  | 0.05, 0.7, 0.1, 1             | Mission Control open                             |
// | Emphasized-accelerate  | 0.3, 0, 0.8, 0.15             | (reserved)                                       |
// | Spring smooth          | stiffness 130, damping 18.9   | (SwiftUI default: response 0.55, damping 0.825)  |
// | Spring snappy          | 158 / 21.4                    | (reserved)                                       |
// | Spring bouncy          | 158 / 17.6                    | power-mode morph, CC toggles, banner in          |
// | Durations (Fluent 2)   | 100 / 150 / 200 / 250 / 300 / 400 ms (Faster .. Slower)                           |
// | Speed per animation    | Slower 0.75x / Normal 1x / Faster 1.35x (durations divided by it)                 |
// Springs: mass 1, k = (2*pi/response)^2, c = 4*pi*dampingFraction/response. Written as WPF easings (SpringEase): the
// spring's own time is mapped onto the animation's length, so a Faster speed plays the same curve quicker.
//
// RULES: Motion.On(id) = master + the animation's switch + Windows' "Animation effects" + not paused for a game; off = the
// change applies at once. Motion.Rich(id) = On + not on battery when "simple animations on battery" is set: the picked
// look; otherwise the look Glass had before (b23, "Classic"). Live loops (Motion.Live) run only while their state lasts,
// the screen is on and no game / fullscreen app is in front, at 30 fps (or 15: Settings > Animations "Live animations").
using System;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    // A real spring (mass 1) as a WPF easing. Ends exactly at 1.
    public class SpringEase : EasingFunctionBase
    {
        readonly double k, c, seconds;
        public SpringEase(double stiffness, double damping, int ms) { k = stiffness; c = damping; seconds = ms / 1000.0; EasingMode = EasingMode.EaseIn; }
        public double Progress(double t) { return EaseInCore(t); }
        protected override double EaseInCore(double t)
        {
            if (t >= 1) return 1;
            if (Theme.ReduceMotion) return 1 - Math.Pow(1 - t, 3); // (no overshoot)
            double w = Math.Sqrt(k), z = c / (2 * w), s = t * seconds;
            if (z >= 1) return 1 - Math.Exp(-w * s) * (1 + w * s);
            double wd = w * Math.Sqrt(1 - z * z);
            return 1 - Math.Exp(-z * w * s) * (Math.Cos(wd * s) + z * w / wd * Math.Sin(wd * s));
        }
        protected override Freezable CreateInstanceCore() { return new SpringEase(k, c, (int)(seconds * 1000)); } // (frozen copies keep the spring)
    }

    // A CSS / Material cubic-bezier as a WPF easing (KeySpline does the maths)
    public class SplineEase : EasingFunctionBase
    {
        readonly KeySpline spline;
        readonly double x1, y1, x2, y2;
        public SplineEase(double x1, double y1, double x2, double y2)
        {
            this.x1 = x1; this.y1 = y1; this.x2 = x2; this.y2 = y2;
            spline = new KeySpline(x1, y1, x2, y2); spline.Freeze();
            EasingMode = EasingMode.EaseIn;
        }
        public double Progress(double t) { return t >= 1 ? 1 : t <= 0 ? 0 : spline.GetSplineProgress(t); }
        protected override double EaseInCore(double t) { return Progress(t); }
        protected override Freezable CreateInstanceCore() { return new SplineEase(x1, y1, x2, y2); }
    }

    public static class Motion
    {
        // ---------------------------------------------------------- tokens (see the table above)
        public static readonly SplineEase Standard = Frozen(new SplineEase(0.2, 0, 0, 1)), Decelerate = Frozen(new SplineEase(0, 0, 0, 1)),
            Accelerate = Frozen(new SplineEase(0.3, 0, 1, 1)), EmphasizedDecelerate = Frozen(new SplineEase(0.05, 0.7, 0.1, 1)),
            EmphasizedAccelerate = Frozen(new SplineEase(0.3, 0, 0.8, 0.15));
        // (at least 650 ms of spring: 158/17.6 is still ~4% off at 320 ms and jumped to rest at the end; a shorter time plays it faster)
        public static SpringEase Bouncy(int ms) { return Frozen(new SpringEase(158, 17.6, Math.Max(ms, 650))); }
        public static SpringEase Smooth(int ms) { return Frozen(new SpringEase(130, 18.9, ms)); }
        public const int Faster = 100, Fast = 150, Normal = 200, Gentle = 250, Slow = 300, Slower = 400; // ms (Fluent 2)
        // Live loops' frame rate (Settings > Animations): 30 (default, the owner's pick) or 15. Measured: a WPF frame costs ~1 ms of CPU here,
        // so a loop at 30 fps took 3-7% of one core, at 15 about 3% (GLASS-PLAN.md, 12-12 animations)
        public static int LiveFps { get { return Settings.Num("anim_live_fps", 30) < 30 ? 15 : 30; } }

        static T Frozen<T>(T f) where T : Freezable { f.Freeze(); return f; }

        // ---------------------------------------------------------- the animations (Settings shows each in its section)
        public class Anim
        {
            public string Id, Section, Name, Look, Look2; public bool Live; // Look2: the 2nd pick (null: one look)
            public Anim(string id, string section, string name, string look, bool live = false, string look2 = null) { Id = id; Section = section; Name = name; Look = look; Live = live; Look2 = look2; }
        }

        public static readonly Anim[] All =
        {
            new Anim("battery_charge", "Menu Bar", "Battery while charging", "The fill pulses gently every few seconds while it charges", true),
            new Anim("volume", "Menu Bar", "Volume change", "The speaker's waves step in"),
            new Anim("wifi_search", "Menu Bar", "Wi-Fi searching", "The arcs light in turn until it connects", true),
            new Anim("battery_color", "Menu Bar", "Battery colour", "Crossfades: green plugged in, yellow saving, red low"),
            new Anim("power_mode", "Menu Bar", "Power-mode icon", "Shrinks, turns, swaps and springs back"),
            new Anim("cc_toggles", "Menu Bar", "Control Center toggles", "A spring press"),
            new Anim("island", "Menu Bar", "Island grows", "A smooth morph, no overshoot"),
            new Anim("friday_listen", "Menu Bar", "FRIDAY listening", "A ring pulses out around her island", true),
            new Anim("now_bars", "Menu Bar", "Now Playing bars", "Four bars at their own pace while music plays", true),
            new Anim("dock_launch", "Dock", "App launch", "Decaying bounces until its window appears"),
            new Anim("dock_magnify", "Dock", "Magnification", "Subtle 1.3x, falling off over 2-3 icons"),
            new Anim("minimize", "Dock", "Minimize window", "Genie into its Dock icon"),
            new Anim("menus", "General", "Menus and dropdowns", "Scale and fade from the top edge"),
            new Anim("windows", "General", "Other windows", "Settings, Games, prompts: as before"),
            new Anim("spotlight", "Desktop", "Spotlight", "Scales in with a fade"),
            new Anim("apps_open", "Desktop", "Apps grid opening", "Icons grow in, row by row"),
            new Anim("mission", "Desktop", "Mission Control", "Windows glide to the grid and back"),
            new Anim("banner", "Notifications", "Notification banner", "Springs down from the top"),
            new Anim("widgets", "Widgets", "Widgets", "Month slides, dimming, today's glow: as before"),
            // round 2 (the owner's 20 more): 1st look first, the 2nd after it
            new Anim("bt_on", "Menu Bar", "Bluetooth turning on", "Pops in", false, "Rises in from below"),
            new Anim("bt_search", "Menu Bar", "Bluetooth connecting", "Two rings ripple out", true, "Breathes"),
            new Anim("bt_connected", "Menu Bar", "Bluetooth connected", "Turns blue with a pop", false, "Turns blue with one ripple"),
            new Anim("clock", "Menu Bar", "Clock minute change", "Only the changed digits roll up", false, "A soft blink"),
            new Anim("bell", "Dock", "New notification", "The app's icon rings like a bell, its badge pops", false, "The badge pops"),
            new Anim("privacy", "Menu Bar", "Mic / camera in use", "A glow ring around the dot every few seconds", true, "The dot breathes every few seconds"),
            new Anim("focus", "Menu Bar", "Focus", "Control Center: turns purple, the sun spins into the moon", false, "Turns purple, the moon turns in"),
            new Anim("brightness", "Menu Bar", "Brightness change", "The HUD rises, its bar glides", false, "The sun's rays spin and grow"),
            new Anim("nc_open", "Notifications", "Notification Center", "Slides in, rows follow one by one", false, "Scales from the corner"),
            new Anim("widgets_in", "Widgets", "Widgets appearing", "One after another, rising", false, "One after another, scaling"),
            new Anim("widget_refresh", "Widgets", "Widget refresh", "Weather: the content dips as it updates", false, "Weather: three dots pulse while it loads"),
            new Anim("screenshot", "Desktop", "Screenshot", "A flash, then the picture shrinks to the corner"),
            new Anim("download", "Dock", "Downloads", "In the island: the arrow bobs, a ring fills, then a green tick", true, "In the island: a thin bar fills, then a green tick"),
            new Anim("trash", "Dock", "Trash", "Squashes when something is dropped in, shakes when emptied"),
            new Anim("settings_page", "General", "Settings page change", "The highlight glides, the page slides in", false, "The page slides in"),
            new Anim("switches", "General", "Switches", "A stretchy knob", false, "A spring slide"),
            new Anim("buttons", "General", "Button press", "A spring press", false, "A ripple from the press"),
            new Anim("glass_colour", "General", "Glass colour change", "The glass crossfades to the new colour"),
        };

        // The animation plays (the picked look or the Classic one); false = the change applies at once
        public static bool On(string id)
        {
            if (forcedOff || !Settings.On("anim", true) || !Settings.On("anim_" + id, true)) return false;
            if (Settings.On("anim_follow_windows", true) && !SystemParameters.ClientAreaAnimation) return false; // Windows' "Animation effects"
            if (Settings.On("anim_game_pause", true) && Gaming) return false;
            return true;
        }

        // The owner's picked look; false = Classic (on battery with "simple animations on battery")
        public static bool Rich(string id) { return On(id) && !(id != "battery_low" && Settings.On("anim_battery_simple", true) && OnBattery); } // (the ≤ 5% pulse is a warning, not decoration: it runs on battery, where it is only ever needed)

        public static readonly double[] Speeds = { 0.75, 1, 1.35 };
        public static readonly string[] SpeedNames = { "Slower", "Normal", "Faster" };
        public static double Speed(string id) { double s = Settings.Num("anim_" + id + "_speed", 1); return s < 0.5 || s > 2 ? 1 : s; }
        // The 1st or 2nd picked look (Settings: Style); 0 for an animation with one look
        public static int Style(string id) { return Settings.Num("anim_" + id + "_style", 0) >= 1 ? 1 : 0; }
        public static readonly string[] StyleNames = { "1st", "2nd" };

        public static int Ms(string id, double ms) { return (int)Math.Round(ms / Speed(id)); }

        // A zero length when off: an existing animation jumps straight to its end (its Completed still runs)
        public static TimeSpan T(string id, double ms) { return TimeSpan.FromMilliseconds(On(id) ? Ms(id, ms) : 0); }

        static bool forcedOff; // (the self-check: off without writing the settings file)
        static int gameAt; static bool gameKnown, game;
        static bool Gaming
        {
            get
            {
                // the same check the HUD and banners use, at most every 2 s (animations start in bursts)
                if (!gameKnown || unchecked(Environment.TickCount - gameAt) > 2000) { gameAt = Environment.TickCount; gameKnown = true; game = Glass.Focus.GameHold() != null; }
                return game;
            }
        }

        static bool OnBattery { get { return System.Windows.Forms.SystemInformation.PowerStatus.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Offline; } }

        // ---------------------------------------------------------- live loops
        class Loop { public string Id; public Func<bool> State; public Action<bool> Run; public bool Running; }
        static readonly List<Loop> loops = new List<Loop>();
        static DispatcherTimer liveCheck;

        // A loop that plays while state() is true: run(true) starts it, run(false) stops it. Checked when told (Recheck)
        // and every second while some state is true (a game coming to the front, the screen going off)
        public static void Live(string id, Func<bool> state, Action<bool> run) { loops.Add(new Loop { Id = id, State = state, Run = run }); Recheck(); }

        // The frame rate changed: running loops start again at the new one
        public static void Restart()
        {
            foreach (Loop l in loops) if (l.Running) { l.Running = false; try { l.Run(false); } catch (Exception e) { Log.Write(e); } }
            Recheck(); // (the music bars read it again within 3 s: Bars.Watch)
        }

        public static void Recheck()
        {
            bool any = false, allowed = true, checkedAllowed = false;
            foreach (Loop l in loops)
            {
                bool st = false;
                try { st = l.State(); } catch (Exception e) { Log.Write(e); }
                any |= st && Settings.On("anim", true) && Settings.On("anim_" + l.Id, true); // (a look switched off needs no 1 s recheck)
                if (st && !checkedAllowed) { checkedAllowed = true; allowed = Spectrum.ScreenIsOn && !Gaming; } // (always paused under a game or fullscreen app)
                bool want = st && allowed && Rich(l.Id);
                if (want == l.Running) continue;
                l.Running = want;
                try { l.Run(want); } catch (Exception e) { Log.Write(e); }
            }
            if (any && liveCheck == null) { liveCheck = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) }; liveCheck.Tick += (s, e) => Recheck(); }
            if (liveCheck != null) { if (any) liveCheck.Start(); else liveCheck.Stop(); } // (nothing live: no timer at all)
        }

        // Live loops are kept at LiveFps (15 / 30): the eye barely tells on these small things, and each frame costs CPU
        public static T Capped<T>(T a) where T : Timeline { Timeline.SetDesiredFrameRate(a, LiveFps); return a; }

        // ---------------------------------------------------------- the looks

        // The element's own transforms (scale, rotate, then move), made if it has none; null if it has another transform of its own
        static TransformGroup Transforms(UIElement e)
        {
            var g = e.RenderTransform as TransformGroup;
            if (g != null && g.Children.Count == 3 && g.Children[0] is ScaleTransform && g.Children[1] is RotateTransform && g.Children[2] is TranslateTransform) return g;
            if (e.RenderTransform != null && e.RenderTransform != Transform.Identity) return null;
            g = new TransformGroup();
            g.Children.Add(new ScaleTransform(1, 1));
            g.Children.Add(new RotateTransform(0));
            g.Children.Add(new TranslateTransform());
            e.RenderTransformOrigin = new Point(0.5, 0.5);
            e.RenderTransform = g;
            return g;
        }

        static void Scale(ScaleTransform st, AnimationTimeline a) { st.BeginAnimation(ScaleTransform.ScaleXProperty, a); st.BeginAnimation(ScaleTransform.ScaleYProperty, a); }

        // Power-mode icon: shrinks and turns a little, the glyph swaps, then it springs back (400 ms, bouncy 158 / 17.6)
        public static void Morph(TextBlock icon, string glyph)
        {
            if (icon.Text == glyph) return;
            var g = Rich("power_mode") && icon.Text.Length > 0 ? Transforms(icon) : null;
            if (g == null) { icon.Text = glyph; return; }
            var st = (ScaleTransform)g.Children[0]; var rt = (RotateTransform)g.Children[1];
            int outMs = Ms("power_mode", 120), backMs = Ms("power_mode", 280);
            var shrink = new DoubleAnimation(0.55, TimeSpan.FromMilliseconds(outMs)) { EasingFunction = Accelerate };
            shrink.Completed += (s, e) =>
            {
                icon.Text = glyph;
                Scale(st, new DoubleAnimation(0.55, 1, TimeSpan.FromMilliseconds(backMs)) { EasingFunction = Bouncy(280) });
                rt.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(-25, 0, TimeSpan.FromMilliseconds(backMs)) { EasingFunction = Bouncy(280) });
            };
            Scale(st, shrink);
            rt.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(-25, TimeSpan.FromMilliseconds(outMs)) { EasingFunction = Accelerate });
        }

        // Control Center toggles: a press sinks to 0.85, letting go springs back (350 ms, bouncy)
        public static void SpringPress(FrameworkElement e)
        {
            e.PreviewMouseLeftButtonDown += (s, x) =>
            {
                if (!Rich("cc_toggles")) return;
                var g = Transforms(e);
                if (g != null) Scale((ScaleTransform)g.Children[0], new DoubleAnimation(0.85, TimeSpan.FromMilliseconds(Ms("cc_toggles", Faster))) { EasingFunction = Decelerate });
            };
            Action back = () =>
            {
                var g = e.RenderTransform as TransformGroup;
                if (g == null || g.Children.Count != 3 || !(g.Children[0] is ScaleTransform)) return;
                var st = (ScaleTransform)g.Children[0];
                if (st.ScaleX == 1 && !st.HasAnimatedProperties) return;
                Scale(st, new DoubleAnimation(1, TimeSpan.FromMilliseconds(Ms("cc_toggles", 350))) { EasingFunction = Bouncy(350) });
            };
            e.PreviewMouseLeftButtonUp += (s, x) => back();
            e.MouseLeave += (s, x) => back();
        }

        // Volume: the lit wave arcs step in one after another (160 ms each). Arcs = the icon's children after the body
        public static void Waves(Panel icon)
        {
            if (icon == null || !Rich("volume")) return;
            int step = Ms("volume", 160), k = 0;
            for (int i = 1; i < icon.Children.Count; i++)
            {
                UIElement arc = icon.Children[i];
                if (arc.Opacity < 1) continue; // (an unlit arc stays faint)
                var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(step * (k + 1)), FillBehavior = FillBehavior.Stop };
                a.KeyFrames.Add(new DiscreteDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.Zero)));
                a.KeyFrames.Add(new LinearDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(step * k))));
                a.KeyFrames.Add(new EasingDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(step * (k + 1))), Decelerate));
                arc.BeginAnimation(UIElement.OpacityProperty, a);
                k++;
            }
        }

        // Endless loops started as clocks of their own, so that stopping one really ends it: BeginAnimation(dp, null) only
        // detaches a Forever clock, which kept WPF ticking until a GC (the 1-9% CPU for 5-25 s after a live loop stopped)
        sealed class Loops
        {
            readonly List<AnimationClock> clocks = new List<AnimationClock>();
            public bool Running { get { return clocks.Count > 0; } }
            public void Run(AnimationTimeline a, params Tuple<IAnimatable, DependencyProperty>[] on)
            {
                AnimationClock c = a.CreateClock();
                foreach (var t in on) t.Item1.ApplyAnimationClock(t.Item2, c);
                clocks.Add(c);
            }
            public void Run(IAnimatable target, DependencyProperty dp, AnimationTimeline a) { Run(a, Tuple.Create(target, dp)); }
            public void RunScale(ScaleTransform st, AnimationTimeline a) { Run(a, Tuple.Create((IAnimatable)st, ScaleTransform.ScaleXProperty), Tuple.Create((IAnimatable)st, ScaleTransform.ScaleYProperty)); }
            public void Stop() { foreach (AnimationClock c in clocks) if (c.Controller != null) c.Controller.Remove(); clocks.Clear(); }
        }

        // Wi-Fi searching: inner, middle, outer arc light in turn (300 ms each), round and round, at LiveFps. arcs(): the icon's
        // arcs, inner first, read when it starts: the stop ends those, even if the icon was replaced meanwhile
        public static Action<bool> Sweep(Func<UIElement[]> arcsNow)
        {
            var loops = new Loops();
            return on =>
            {
                loops.Stop();
                if (!on) return;
                UIElement[] arcs = arcsNow();
                if (arcs != null) Sweep(arcs, loops);
            };
        }

        static void Sweep(UIElement[] arcs, Loops loops)
        {
            int each = Ms("wifi_search", 300), cycle = each * arcs.Length;
            for (int i = 0; i < arcs.Length; i++)
            {
                var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(cycle), RepeatBehavior = RepeatBehavior.Forever };
                a.KeyFrames.Add(new LinearDoubleKeyFrame(0.3, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(each * i))));
                a.KeyFrames.Add(new LinearDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(each * i + each / 2))));
                a.KeyFrames.Add(new LinearDoubleKeyFrame(0.3, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(each * (i + 1)))));
                a.KeyFrames.Add(new LinearDoubleKeyFrame(0.3, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(cycle))));
                loops.Run(arcs[i], UIElement.OpacityProperty, Capped(a));
            }
        }

        // Battery charging: the fill pulses, dimming to 45% and back (1.6 s, sine); once: one pulse (see Rested)
        public static Action<bool> Pulse(UIElement fill, bool once = false)
        {
            var loops = new Loops();
            return on =>
            {
                loops.Stop();
                if (!on) return;
                var half = TimeSpan.FromMilliseconds(Ms("battery_charge", 800));
                loops.Run(fill, UIElement.OpacityProperty, Capped(new DoubleAnimation(1, 0.45, half)
                    { AutoReverse = true, RepeatBehavior = Times(once), EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } }));
            };
        }

        static RepeatBehavior Times(bool once) { return once ? new RepeatBehavior(1) : RepeatBehavior.Forever; }

        // A live loop that plays one cycle, rests restMs with no clock running (idle CPU near 0), then plays again, while on.
        // run: a look built with once = true; cycleMs: one cycle at the speed set now (battery charging, the mic in use)
        public static Action<bool> Rested(Action<bool> run, Func<int> cycleMs, int restMs)
        {
            DispatcherTimer again = null;
            return on =>
            {
                if (again != null) again.Stop();
                run(false);
                if (!on) return;
                run(true);
                if (again == null) { again = new DispatcherTimer(); again.Tick += (s, e) => { run(false); run(true); }; }
                again.Interval = TimeSpan.FromMilliseconds(cycleMs() + restMs);
                again.Start();
            };
        }

        // FRIDAY listening: an outline ring expands and fades around her island, every 1.2 s, at LiveFps
        public static Action<bool> Ring(Grid host, Brush ink) { return Rings(host, ink, "friday_listen", 14, 1, 1.7, 1200, 1); }

        // Outline rings growing out of host's middle and fading, round and round (count rings, evenly staggered), at LiveFps
        public static Action<bool> Rings(Grid host, Brush ink, string id, double size, double from, double to, int periodMs, int count, bool once = false)
        {
            var rings = new List<Ellipse>();
            var loops = new Loops();
            return on =>
            {
                if (!on)
                {
                    loops.Stop(); // (endless clocks keep WPF drawing even on a removed element: stopped first)
                    foreach (Ellipse r in rings) host.Children.Remove(r);
                    rings.Clear(); return;
                }
                if (rings.Count > 0) return;
                var period = TimeSpan.FromMilliseconds(Ms(id, periodMs));
                for (int i = 0; i < count; i++)
                {
                    var r = new Ellipse { Width = size, Height = size, Stroke = ink, StrokeThickness = 1.4, IsHitTestVisible = false, Opacity = 0,
                        RenderTransformOrigin = new Point(0.5, 0.5), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                    var st = new ScaleTransform(from, from);
                    r.RenderTransform = st;
                    host.Children.Insert(0, r);
                    rings.Add(r);
                    var begin = TimeSpan.FromMilliseconds(period.TotalMilliseconds * i / count);
                    loops.RunScale(st, Capped(new DoubleAnimation(from, to, period) { BeginTime = begin, RepeatBehavior = Times(once), EasingFunction = Decelerate }));
                    loops.Run(r, UIElement.OpacityProperty, Capped(new DoubleAnimation(0.85, 0, period) { BeginTime = begin, RepeatBehavior = Times(once), EasingFunction = Decelerate }));
                }
            };
        }

        // ---------------------------------------------------------- round 2: one-shot looks on any element (callers check Rich and Style)

        static ScaleTransform ScaleOf(UIElement e) { var g = Transforms(e); return g == null ? null : (ScaleTransform)g.Children[0]; }

        // Values evenly spaced over ms, each step eased
        static DoubleAnimationUsingKeyFrames Keys(int ms, IEasingFunction ease, params double[] v)
        {
            var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(ms) };
            for (int i = 0; i < v.Length; i++)
                a.KeyFrames.Add(new EasingDoubleKeyFrame(v[i], KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(v.Length == 1 ? 0 : (double)ms * i / (v.Length - 1))), i == 0 ? null : ease));
            return a;
        }

        // Grows from `from` to full size with a bounce, fading in, after delayMs hidden (Bluetooth on, a badge, a tick)
        public static void Pop(UIElement e, string id, double from, int ms, int delayMs = 0)
        {
            var st = ScaleOf(e); if (st == null) return;
            int t = Ms(id, ms), wait = Ms(id, delayMs);
            Scale(st, Held(from, 1, wait, t, Bouncy(ms)));
            e.BeginAnimation(UIElement.OpacityProperty, Held(0, 1, wait, t / 2, Decelerate));
        }

        // Scale through the values, e.g. 1, 1.4, 1 (Bluetooth connected) or 0, 1.3, 1 (a badge)
        public static void Swell(UIElement e, string id, int ms, params double[] v)
        {
            var st = ScaleOf(e); if (st == null) return;
            Scale(st, Keys(Ms(id, ms), Decelerate, v));
        }

        // Rises px into place while a clip reveals it from the bottom (Bluetooth on, 2nd)
        public static void RiseIn(FrameworkElement e, string id, double px, int ms)
        {
            var g = Transforms(e); if (g == null) return;
            var d = TimeSpan.FromMilliseconds(Ms(id, ms));
            double w = Math.Max(1, e.ActualWidth), h = Math.Max(1, e.ActualHeight);
            var clip = new RectangleGeometry(new Rect(0, h, w, 0));
            e.Clip = clip;
            var reveal = new RectAnimation(new Rect(0, 0, w, h), d) { EasingFunction = EmphasizedDecelerate };
            reveal.Completed += (s, x) => { if (e.Clip == clip) e.Clip = null; };
            clip.BeginAnimation(RectangleGeometry.RectProperty, reveal);
            ((TranslateTransform)g.Children[2]).BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(px, 0, d) { EasingFunction = EmphasizedDecelerate });
        }

        // A sideways shake (Trash emptied): 0, -4, 4, -4, 4, -2, 0 px
        public static void Shake(UIElement e, string id, int ms)
        {
            var g = Transforms(e); if (g == null) return;
            ((TranslateTransform)g.Children[2]).BeginAnimation(TranslateTransform.XProperty, Keys(Ms(id, ms), null, 0, -4, 4, -4, 4, -2, 0));
        }

        // Squashes from the bottom and springs back (something dropped into the Trash)
        public static void Squash(UIElement e, string id, int ms)
        {
            var st = ScaleOf(e); if (st == null) return;
            e.RenderTransformOrigin = new Point(0.5, 1);
            int t = Ms(id, ms);
            var x = Keys(t, Decelerate, 1.15, 0.95, 1); var y = Keys(t, Decelerate, 0.82, 1.06, 1);
            y.Completed += (s, a) => e.RenderTransformOrigin = new Point(0.5, 0.5);
            st.BeginAnimation(ScaleTransform.ScaleXProperty, x);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, y);
        }

        // Swings from its top through the angles (a bell ringing)
        public static void Swing(UIElement e, string id, int ms, params double[] angles)
        {
            var g = Transforms(e); if (g == null) return;
            e.RenderTransformOrigin = new Point(0.5, 0);
            var a = Keys(Ms(id, ms), Decelerate, angles);
            a.Completed += (s, x) => e.RenderTransformOrigin = new Point(0.5, 0.5);
            ((RotateTransform)g.Children[1]).BeginAnimation(RotateTransform.AngleProperty, a);
        }

        // Dips to `low` and back (clock blink 0.3, widget refresh 0.35)
        public static void Dip(UIElement e, string id, double low, int ms)
        {
            var a = Keys(Ms(id, ms), Standard, 1, low, 1);
            a.FillBehavior = FillBehavior.Stop;
            e.BeginAnimation(UIElement.OpacityProperty, a);
        }

        // One outline ring out of host's middle (Bluetooth connected, 2nd)
        public static void RingOnce(Grid host, Brush ink, string id, double size, double from, double to, int ms)
        {
            var r = new Ellipse { Width = size, Height = size, Stroke = ink, StrokeThickness = 1.4, IsHitTestVisible = false, RenderTransformOrigin = new Point(0.5, 0.5),
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var st = new ScaleTransform(from, from);
            r.RenderTransform = st;
            host.Children.Insert(0, r);
            var d = TimeSpan.FromMilliseconds(Ms(id, ms));
            var fade = new DoubleAnimation(0.9, 0, d) { EasingFunction = EmphasizedDecelerate };
            fade.Completed += (s, x) => host.Children.Remove(r);
            Scale(st, new DoubleAnimation(from, to, d) { EasingFunction = EmphasizedDecelerate });
            r.BeginAnimation(UIElement.OpacityProperty, fade);
        }

        // Breathing, round and round while on (opacity to `low`, scale to `scale`, there and back in periodMs), at LiveFps
        public static Action<bool> Breathe(UIElement e, string id, double low, double scale, int periodMs, bool once = false)
        {
            var loops = new Loops();
            return on =>
            {
                loops.Stop();
                if (!on) return;
                var st = ScaleOf(e);
                var half = TimeSpan.FromMilliseconds(Ms(id, periodMs) / 2);
                var ease = new SineEase { EasingMode = EasingMode.EaseInOut };
                loops.Run(e, UIElement.OpacityProperty, Capped(new DoubleAnimation(1, low, half) { AutoReverse = true, RepeatBehavior = Times(once), EasingFunction = ease }));
                if (st != null && scale != 1) loops.RunScale(st, Capped(new DoubleAnimation(1, scale, half) { AutoReverse = true, RepeatBehavior = Times(once), EasingFunction = ease }));
            };
        }

        // Rows rising dy px into place and fading in, `gap` ms apart from `start` ms (Notification Center's cards). Nothing held
        // after: each animation stops on its own value. A row with a transform of its own only fades.
        public static void Stagger(IEnumerable<UIElement> rows, string id, double dy, int ms, int gap, int start, bool sideways = false)
        {
            int k = 0, t = Ms(id, ms);
            foreach (UIElement r in rows)
            {
                int wait = Ms(id, start + gap * k++);
                if (k > (gap > 0 ? 12 : 40)) break; // (only what's on screen)
                Func<double, double, DoubleAnimationUsingKeyFrames> held = (a, b) => Held(a, b, wait, t, EmphasizedDecelerate);
                r.BeginAnimation(UIElement.OpacityProperty, held(0, r.Opacity));
                if (r.RenderTransform == null || r.RenderTransform == Transform.Identity)
                {
                    var move = new TranslateTransform();
                    r.RenderTransform = move;
                    var a = held(dy, 0);
                    a.Completed += (s, e) => { if (r.RenderTransform == move) r.RenderTransform = null; };
                    move.BeginAnimation(sideways ? TranslateTransform.XProperty : TranslateTransform.YProperty, a);
                }
            }
        }

        // Turns in from `angle` and grows from `from`, with a bounce (Focus moon, 2nd; brightness sun, 2nd)
        public static void Turn(UIElement e, string id, double angle, int ms, params double[] scales)
        {
            var g = Transforms(e); if (g == null) return;
            int t = Ms(id, ms);
            ((RotateTransform)g.Children[1]).BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(angle, 0, TimeSpan.FromMilliseconds(t)) { EasingFunction = Bouncy(ms) });
            Scale((ScaleTransform)g.Children[0], scales.Length == 1 ? (AnimationTimeline)new DoubleAnimation(scales[0], 1, TimeSpan.FromMilliseconds(t)) { EasingFunction = Bouncy(ms) } : Keys(t, Decelerate, scales));
        }

        // A glyph spins a full turn and becomes another at half way (Focus: sun to moon)
        public static void Spin(TextBlock e, string id, string first, string then, int ms)
        {
            var g = Transforms(e); if (g == null) { e.Text = then; return; }
            var rt = (RotateTransform)g.Children[1];
            int t = Ms(id, ms);
            e.Text = first;
            var half = new DoubleAnimation(0, 180, TimeSpan.FromMilliseconds(t * 0.4)) { EasingFunction = Accelerate };
            half.Completed += (s, x) => { e.Text = then; rt.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(180, 360, TimeSpan.FromMilliseconds(t * 0.6)) { EasingFunction = Bouncy((int)(ms * 0.6)) }); };
            rt.BeginAnimation(RotateTransform.AngleProperty, half);
        }

        // a -> b after `wait` ms (held at a until then), over len ms; stops on its own value (the base must be b)
        public static DoubleAnimationUsingKeyFrames Held(double a, double b, int wait, int len, IEasingFunction ease)
        {
            var x = new DoubleAnimationUsingKeyFrames { FillBehavior = FillBehavior.Stop };
            x.KeyFrames.Add(new DiscreteDoubleKeyFrame(a, KeyTime.FromTimeSpan(TimeSpan.Zero)));
            x.KeyFrames.Add(new DiscreteDoubleKeyFrame(a, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(wait))));
            x.KeyFrames.Add(new EasingDoubleKeyFrame(b, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(wait + len)), ease));
            return x;
        }

        // Three dots pulsing one after another (700 ms each, 150 ms apart) at the end of host while on (a widget loading)
        public static Action<bool> Dots(Panel host, string id, Brush ink)
        {
            StackPanel row = null;
            var loops = new Loops();
            return on =>
            {
                if (!on)
                {
                    if (row == null) return;
                    loops.Stop(); // (stopped before removing: see Rings)
                    host.Children.Remove(row); row = null; return;
                }
                if (row != null) return;
                row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 6, 0, 0) };
                int t = Ms(id, 700);
                for (int i = 0; i < 3; i++)
                {
                    var d = new Ellipse { Width = 5, Height = 5, Fill = ink, Margin = new Thickness(0, 0, 4, 0), Opacity = 0.3 };
                    row.Children.Add(d);
                    var a = Keys(t, new SineEase { EasingMode = EasingMode.EaseInOut }, 0.3, 1, 0.3);
                    a.BeginTime = TimeSpan.FromMilliseconds(Ms(id, 150 * i));
                    a.RepeatBehavior = RepeatBehavior.Forever;
                    loops.Run(d, UIElement.OpacityProperty, Capped(a));
                }
                host.Children.Add(row);
            };
        }

        // Bobs down px and back, round and round (a download's arrow), at LiveFps
        public static Action<bool> Bob(UIElement e, string id, double px, int periodMs)
        {
            var loops = new Loops();
            return on =>
            {
                loops.Stop();
                if (!on) return;
                var g = Transforms(e); if (g == null) return;
                var move = (TranslateTransform)g.Children[2];
                loops.Run(move, TranslateTransform.YProperty, Capped(new DoubleAnimation(0, px, TimeSpan.FromMilliseconds(Ms(id, periodMs) / 2))
                    { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } }));
            };
        }

        // Settings > Animations "Buttons": a press springs 1, .92, 1.03, 1 (2nd: a ripple spreads from where it was pressed).
        // Gives how long the look still has to play, for a page that redraws on the click (the redraw replaces the button).
        public static Func<int> Press(Border b, string id)
        {
            DateTime downAt = DateTime.MinValue;
            int len = Style(id) == 1 ? 550 : 380;
            Canvas layer = null;
            if (Style(id) == 1 && Rich(id))
            {
                var inside = b.Child; b.Child = null;
                var g = new Grid();
                layer = new Canvas { IsHitTestVisible = false };
                double r = b.CornerRadius.TopLeft;
                layer.SizeChanged += (s, e) => layer.Clip = new RectangleGeometry(new Rect(e.NewSize), r, r);
                g.Children.Add(layer);
                if (inside != null) g.Children.Add(inside);
                b.Child = g;
                b.Padding = new Thickness(0); // (the text keeps its place: its margin takes the padding)
            }
            b.PreviewMouseLeftButtonDown += (s, e) =>
            {
                if (!Rich(id)) return;
                downAt = DateTime.UtcNow;
                int t = Ms(id, len);
                if (layer == null) { var st = ScaleOf(b); if (st != null) Scale(st, Keys(t, Decelerate, 1, 0.92, 1.03, 1)); return; }
                Point p = e.GetPosition(layer);
                double far = Math.Sqrt(Math.Pow(Math.Max(p.X, layer.ActualWidth - p.X), 2) + Math.Pow(Math.Max(p.Y, layer.ActualHeight - p.Y), 2));
                var ink = b.Child is Grid && ((Grid)b.Child).Children.Count > 1 && ((Grid)b.Child).Children[1] is TextBlock ? ((TextBlock)((Grid)b.Child).Children[1]).Foreground : Brushes.Gray;
                var dot = new Ellipse { Width = 2 * far, Height = 2 * far, Fill = ink, Opacity = 0.18, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(0, 0) };
                Canvas.SetLeft(dot, p.X - far); Canvas.SetTop(dot, p.Y - far);
                layer.Children.Add(dot);
                Scale((ScaleTransform)dot.RenderTransform, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(t)) { EasingFunction = EmphasizedDecelerate });
                var fade = new DoubleAnimation(0.18, 0, TimeSpan.FromMilliseconds(t)) { EasingFunction = Accelerate };
                fade.Completed += (x, y) => layer.Children.Remove(dot);
                dot.BeginAnimation(UIElement.OpacityProperty, fade);
            };
            return () => downAt == DateTime.MinValue ? 0 : Math.Max(0, Ms(id, len) - (int)(DateTime.UtcNow - downAt).TotalMilliseconds);
        }

        // Settings > Animations "Switches": the knob slides across (1st: stretching on its way; 2nd: a plain spring slide, 380 ms)
        // and the track takes its new colour (250 ms); then done() redraws it as it now is. False: no look (do it at once).
        public static bool Flip(Border track, Ellipse knob, bool toOn, Brush fill, string id, Action done)
        {
            if (!Rich(id)) return false;
            track.Tag = "flipping"; // (a second click meanwhile is ignored)
            int t = Ms(id, 380);
            double travel = (toOn ? 1 : -1) * (track.Width - knob.Width - knob.Margin.Left - knob.Margin.Right);
            var move = new TranslateTransform();
            var stretch = new ScaleTransform();
            var both = new TransformGroup();
            both.Children.Add(stretch);
            both.Children.Add(move);
            knob.RenderTransform = both;
            knob.RenderTransformOrigin = new Point(toOn ? 0 : 1, 0.5); // (stretches from its back edge, the way it goes)
            var slide = new DoubleAnimation(0, travel, TimeSpan.FromMilliseconds(t)) { EasingFunction = Bouncy(380) };
            slide.Completed += (s, e) => { track.Tag = null; try { done(); } catch (Exception ex) { Log.Write(ex); } };
            move.BeginAnimation(TranslateTransform.XProperty, slide);
            if (Style(id) == 0) stretch.BeginAnimation(ScaleTransform.ScaleXProperty, Keys(t, Decelerate, 1, 36.0 / 26, 1)); // (grows the way it goes: a transform, no layout)
            var from = track.Background as SolidColorBrush; var to = fill as SolidColorBrush;
            if (from != null && to != null) { var b = new SolidColorBrush(from.Color); track.Background = b; Tint(b, to.Color, id, 250); }
            return true;
        }

        // A brush's colour glides (Bluetooth blue, Focus purple); at once when the animation can't play
        public static void Tint(SolidColorBrush b, Color to, string id, int ms)
        {
            if (b.IsFrozen) return;
            if (!Rich(id)) { b.BeginAnimation(SolidColorBrush.ColorProperty, null); b.Color = to; return; }
            b.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, TimeSpan.FromMilliseconds(Ms(id, ms))) { EasingFunction = Standard });
        }

        // Now Playing bars without the sound (Settings > Menu Bar "Music bars move with the sound" off): 4 periods, 450-680 ms
        static readonly double[] periods = { 450, 530, 610, 680 };
        public static double BarLevel(int i, double seconds)
        {
            double p = periods[i % periods.Length] / 1000.0 / Speed("now_bars");
            return 0.25 + 0.65 * (0.5 + 0.5 * Math.Sin(2 * Math.PI * seconds / p + i * 1.7));
        }

        // Dock launch: decaying bounces, ~900 ms a cycle (3 hops, each lower), 0..1 of the full height
        public static double Hop(double seconds)
        {
            double cycle = Ms("dock_launch", 900) / 1000.0, u = (seconds % cycle) / cycle;
            return Math.Abs(Math.Sin(3 * Math.PI * u)) * Math.Exp(-2.2 * u);
        }

        // --shot self-check: everything off = no animation; easings start at 0 and end exactly at 1
        public static string Check()
        {
            try
            {
                bool ok = Math.Abs(Bouncy(400).Progress(1) - 1) < 1e-9 && Math.Abs(Smooth(300).Progress(0)) < 1e-9 && Math.Abs(Standard.Progress(1) - 1) < 1e-9
                    && Standard.Progress(0.5) > 0.7 && Hop(0) < 1e-9 && BarLevel(0, 0) > 0.2;
                forcedOff = true;
                foreach (Anim a in All) ok &= !On(a.Id) && !Rich(a.Id) && T(a.Id, 300) == TimeSpan.Zero;
                return (ok ? "PASS" : "FAIL") + " animations: easings end at 1; with Animations off every one is instant";
            }
            finally { forcedOff = false; }
        }
    }
}
