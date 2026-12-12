// Glass colour (Settings > General): which colour the frosted glass takes. The Glass slider (GlassWindow.Tint) still sets how
// strong; this only picks the colour. Default = today's look exactly (no wash). Fixed colours wash every glass surface;
// "Match wallpaper" samples the wallpaper once when it changes; "Match each app" colours an app's Dock menu, previews and
// Mission Control ring with its icon's colour; "Each menu its own" gives each menu bar menu its own colour. In the two
// last modes the bar, the Dock and everything else stay Default.
// Readable: the colour is darkened (dark look) or lightened (light look) until the text on it keeps 4.5:1 or better, so
// a wash of it over glass that's already readable stays readable.
using System;
using System.Collections.Generic;
using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glass
{
    public static class GlassColours
    {
        public class Choice { public string Key, Name; public Color? Swatch; public Choice(string k, string n, Color? c) { Key = k; Name = n; Swatch = c; } }

        public static readonly Choice[] All =
        {
            new Choice("default", "Default", null),
            new Choice("frost", "Clear frost", Color.FromRgb(236, 242, 250)),
            new Choice("graphite", "Graphite", Color.FromRgb(70, 72, 80)),
            new Choice("ocean", "Ocean", Color.FromRgb(20, 110, 230)),
            new Choice("teal", "Teal", Color.FromRgb(0, 165, 175)),
            new Choice("mint", "Mint", Color.FromRgb(40, 195, 130)),
            new Choice("lavender", "Lavender", Color.FromRgb(150, 120, 240)),
            new Choice("rose", "Rose", Color.FromRgb(240, 90, 150)),
            new Choice("sunset", "Sunset", Color.FromRgb(255, 150, 40)),
            new Choice("ruby", "Ruby", Color.FromRgb(220, 30, 60)),
            new Choice("wallpaper", "Match wallpaper", null),
            new Choice("perapp", "Match each app", null),
            new Choice("permenu", "Each menu its own", null),
        };

        public static string Mode { get { return Settings.Get("glass_colour", "default"); } }
        public static bool Dynamic(string key) { return key == "wallpaper" || key == "perapp" || key == "permenu"; }

        public static event Action Changed;

        public static void Set(string key)
        {
            Settings.Set("glass_colour", key);
            if (key == "wallpaper") Wallpaper(true);
            if (Changed != null) Changed();
        }

        // How strong: the Glass slider (0 = clear, no colour; 0.5 = as designed); near-solid panels take a fixed amount
        public static double Strength { get { return GlassWindow.Solid ? 0.35 : 0.6 * GlassWindow.Tint; } }

        // The colour a surface takes: menu = its menu's key ("battery", "wifi"…; null for anything else), app = the app's
        // parsing name for its menus and previews; bar / dock: menu "bar" / "dock". Null: no wash (Default)
        public static Color? For(string menu, string app)
        {
            string mode = Mode;
            Color? c = null;
            if (mode == "default") return null;
            if (mode == "perapp") c = app != null ? NowBar.AppColor(app) : null;
            else if (mode == "permenu") c = Menu(menu);
            else if (mode == "wallpaper") c = Wallpaper(false);
            else c = Pick(mode);
            return c.HasValue ? Readable(c.Value, Theme.Light) : (Color?)null;
        }

        // Each menu its own (the bar itself stays Default)
        static Color? Menu(string key)
        {
            switch (key)
            {
                case "battery": case "mode": return Pick("mint");
                case "wifi": case "bt": return Pick("ocean");
                case "sound": return Pick("lavender");
                case "cc": return Pick("graphite");
                case "nc": return Pick("rose");
                case "focus": return Color.FromRgb(94, 92, 230);
                case "cal": return Pick("ruby");
                case "widgets": return Pick("teal");
                case "friday": case "friday-island": return Pick("sunset");
                default: return null;
            }
        }

        static Color? Pick(string key) { foreach (Choice x in All) if (x.Key == key) return x.Swatch; return null; }

        // Text stays readable on it: white text in the dark look needs the colour at most 0.10 luminance (about 7:1),
        // dark text in the light look at least 0.60 (about 9:1); the wash only moves the glass part of the way to it
        public static Color Readable(Color c, bool light)
        {
            double r = Lin(c.R), g = Lin(c.G), b = Lin(c.B), y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if (!light && y > 0.10) { double k = 0.10 / y; r *= k; g *= k; b *= k; }
            if (light && y < 0.60) { double t = (0.60 - y) / (1 - y); r += (1 - r) * t; g += (1 - g) * t; b += (1 - b) * t; }
            return Color.FromRgb(Srgb(r), Srgb(g), Srgb(b));
        }
        static double Lin(byte v) { double s = v / 255.0; return s <= 0.04045 ? s / 12.92 : Math.Pow((s + 0.055) / 1.055, 2.4); }
        static byte Srgb(double l) { double s = l <= 0.0031308 ? 12.92 * l : 1.055 * Math.Pow(l, 1 / 2.4) - 0.055; return (byte)Math.Round(255 * Math.Max(0, Math.Min(1, s))); }

        // The flat surfaces (the menu bar, the full-screen views' plain tint): the base colour washed with the colour
        public static Color Mix(Color baseColour, Color? c)
        {
            if (!c.HasValue) return baseColour;
            double w = Strength;
            Func<byte, byte, byte> l = (a, b) => (byte)Math.Round(a + (b - a) * w);
            return Color.FromArgb(baseColour.A, l(baseColour.R, c.Value.R), l(baseColour.G, c.Value.G), l(baseColour.B, c.Value.B));
        }

        // A glass shader that isn't a GlassWindow's (the Dock) takes the colour: at once, or over 250 ms
        public static void Wash(System.Windows.Media.Effects.ShaderEffect glass, DependencyProperty tint, Color? c, bool glide)
        {
            var to = new System.Windows.Media.Media3D.Point4D(c.HasValue ? c.Value.R / 255.0 : 0, c.HasValue ? c.Value.G / 255.0 : 0, c.HasValue ? c.Value.B / 255.0 : 0, c.HasValue ? Strength : 0);
            Glide(glass, tint, to, glide && Motion.Rich("glass_colour") ? Motion.Ms("glass_colour", 250) : 0);
        }

        // One tint glide per glass shader (GlassWindow.GlassTint and Wash): a new target, or a set at once, replaces the running
        // one (two glides fought, and an instant set within 250 ms was overwritten). One frame loop that ends with the glide
        static readonly Dictionary<System.Windows.Media.Effects.ShaderEffect, Tuple<EventHandler, System.Windows.Media.Media3D.Point4D>> glides =
            new Dictionary<System.Windows.Media.Effects.ShaderEffect, Tuple<EventHandler, System.Windows.Media.Media3D.Point4D>>();
        // One frame of a glide. The last lands exactly on to: a + (b - a) * 1 can miss it by a rounding error, and then the next
        // Glide to the same colour started a new glide (the Now Bar card's glass, tinted every 100 ms, never stopped redrawing)
        static System.Windows.Media.Media3D.Point4D GlideAt(System.Windows.Media.Media3D.Point4D from, System.Windows.Media.Media3D.Point4D to, double t)
        {
            if (t >= 1) return to;
            double p = 1 - Math.Pow(1 - t, 3);
            Func<double, double, double> l = (a, b) => a + (b - a) * p;
            return new System.Windows.Media.Media3D.Point4D(l(from.X, to.X), l(from.Y, to.Y), l(from.Z, to.Z), l(from.W, to.W));
        }
        internal static string GlideCheck()
        {
            var from = new System.Windows.Media.Media3D.Point4D(0.1, 0.7, 0.3, 0.05); var to = new System.Windows.Media.Media3D.Point4D(0.3, 0.1, 0.9, 0.12);
            bool ok = GlideAt(from, to, 1) == to && GlideAt(from, to, 1.2) == to && GlideAt(from, to, 0) == from;
            return (ok ? "PASS" : "FAIL") + " glass tint glide: its last frame is exactly the colour asked for";
        }

        public static void Glide(System.Windows.Media.Effects.ShaderEffect glass, DependencyProperty tint, System.Windows.Media.Media3D.Point4D to, double ms)
        {
            Tuple<EventHandler, System.Windows.Media.Media3D.Point4D> running;
            if (glides.TryGetValue(glass, out running))
            {
                if (ms > 0 && running.Item2 == to) return; // (already on its way there)
                Stop(glass);
            }
            var from = (System.Windows.Media.Media3D.Point4D)glass.GetValue(tint);
            if (ms <= 0 || from == to) { glass.SetValue(tint, to); return; }
            if (from.W <= 0) from = new System.Windows.Media.Media3D.Point4D(to.X, to.Y, to.Z, 0); // (from none: only the strength fades in)
            TimeSpan? began = null;
            EventHandler frame = null;
            frame = (s, e) =>
            {
                TimeSpan now = ((System.Windows.Media.RenderingEventArgs)e).RenderingTime;
                if (!began.HasValue) began = now;
                double t = Math.Min(1, (now - began.Value).TotalMilliseconds / ms);
                glass.SetValue(tint, GlideAt(from, to, t));
                if (t >= 1) Stop(glass);
            };
            glides[glass] = Tuple.Create(frame, to);
            CompositionTarget.Rendering += frame;
        }
        public static void Stop(System.Windows.Media.Effects.ShaderEffect glass)
        {
            Tuple<EventHandler, System.Windows.Media.Media3D.Point4D> running;
            if (!glides.TryGetValue(glass, out running)) return;
            CompositionTarget.Rendering -= running.Item1;
            glides.Remove(glass);
        }

        // ---------------------------------------------------------- Match wallpaper
        static Color? wallColour;
        static bool watching;

        // The wallpaper's main colour, read once (a 48 px decode of Windows' copy of it) and again when it changes; the
        // Windows accent colour when there's no picture (a solid colour or a live wallpaper app)
        internal static Color? WallpaperColour() { Color? c = Wallpaper(false); return c.HasValue ? Readable(c.Value, Theme.Light) : c; } // (the menu bar's "Wallpaper" colour)
        static Color? Wallpaper(bool again)
        {
            if (!watching)
            {
                watching = true;
                Microsoft.Win32.SystemEvents.UserPreferenceChanged += (s, e) =>
                {
                    if (e.Category != Microsoft.Win32.UserPreferenceCategory.Desktop || Mode != "wallpaper") return;
                    Application.Current.Dispatcher.BeginInvoke(new Action(() => { Wallpaper(true); if (Changed != null) Changed(); }));
                };
            }
            if (wallColour.HasValue && !again) return wallColour;
            wallColour = null;
            try
            {
                string path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"Microsoft\Windows\Themes\TranscodedWallpaper");
                if (File.Exists(path))
                {
                    var img = new BitmapImage();
                    img.BeginInit();
                    img.UriSource = new Uri(path);
                    img.DecodePixelWidth = 48;
                    img.CacheOption = BitmapCacheOption.OnLoad;
                    img.CreateOptions = BitmapCreateOptions.IgnoreImageCache;
                    img.EndInit();
                    img.Freeze();
                    Color[] pair = ArtColors.From(img, false);
                    if (pair != null && pair.Length > 0) wallColour = pair[0];
                }
            }
            catch (Exception e) { Log.Write("wallpaper colour: " + e.GetType().Name); } // (the message can hold the user's folder)
            if (!wallColour.HasValue) wallColour = SystemParameters.WindowGlassColor;
            return wallColour;
        }

        // --shot self-check: every colour, washed at full strength, keeps white text readable in the dark look and dark text
        // in the light look (4.5:1 or better against the colour itself)
        public static string Check()
        {
            bool ok = true;
            foreach (Choice x in All)
            {
                if (!x.Swatch.HasValue) continue;
                Color d = Readable(x.Swatch.Value, false), l = Readable(x.Swatch.Value, true);
                ok &= Contrast(Colors.White, d) >= 4.5 && Contrast(Color.FromRgb(28, 28, 30), l) >= 4.5;
            }
            return (ok ? "PASS" : "FAIL") + " glass colours: every colour keeps text at 4.5:1 or better, dark and light";
        }
        static double Contrast(Color a, Color b)
        {
            Func<Color, double> y = c => 0.2126 * Lin(c.R) + 0.7152 * Lin(c.G) + 0.0722 * Lin(c.B);
            double ya = y(a), yb = y(b);
            return (Math.Max(ya, yb) + 0.05) / (Math.Min(ya, yb) + 0.05);
        }
    }
}
