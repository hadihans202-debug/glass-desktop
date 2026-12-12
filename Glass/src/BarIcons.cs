using System;
using System.Linq;
// Menu bar icons drawn as vectors in the style of macOS's symbols (thin round strokes, solid where macOS fills),
// instead of Windows' icon font. All fit a 16 x 16 box.
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public static class BarIcons
    {
        static Path Line(string data, double width) { return new Path { Data = Geometry.Parse(data), Stroke = Theme.BarInk, StrokeThickness = width, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round, StrokeLineJoin = PenLineJoin.Round }; }
        static Path Solid(string data) { return new Path { Data = Geometry.Parse(data), Fill = Theme.BarInk }; }

        static Grid Box(params UIElement[] parts)
        {
            var g = new Grid { Width = 16, Height = 16, VerticalAlignment = VerticalAlignment.Center, SnapsToDevicePixels = true };
            foreach (UIElement p in parts) g.Children.Add(p);
            return g;
        }

        // Settings > Menu Bar "Icon styles": each bar icon's look (bar_icon_<item>), the first of each the mock's
        public static string Style(string item, string def) { return Settings.Get("bar_icon_" + item, def); }

        // Wi-Fi fan: arcs beyond the signal strength are faint. bars -1 = wired, -2 = not connected. Style "bars": four rising bars
        public static FrameworkElement Wifi(int bars)
        {
            if (bars != -1 && Style("wifi", "fan") == "bars")
            {
                int on = bars < 0 ? 0 : Math.Min(4, (bars + 1) * 4 / 6 + (bars > 0 ? 1 : 0));
                var parts = new UIElement[4];
                for (int i = 0; i < 4; i++) // (outermost first, like the fan's arcs: the searching sweep walks them)
                {
                    int k = 3 - i; double h = 4 + k * 3;
                    parts[i] = new Path { Data = new RectangleGeometry(new Rect(1.4 + k * 3.6, 14.2 - h, 2.6, h), 1.2, 1.2), Fill = Theme.BarInk, Opacity = k < on ? 1 : 0.3 };
                }
                return Box(parts);
            }
            if (bars == -1) return Box(Line("M4.5,2.5 H11.5 V8.5 H4.5 Z M8,8.5 V13.5 M3.5,13.5 H12.5", 1.5)); // wired
            int lit = bars < 0 ? 0 : bars <= 1 ? 1 : bars <= 3 ? 2 : 3;
            Path outer = Line("M1.6,6.4 A9,9 0 0 1 14.4,6.4", 1.5), mid = Line("M3.9,8.9 A5.8,5.8 0 0 1 12.1,8.9", 1.5), inner = Line("M6.1,11.2 A2.7,2.7 0 0 1 9.9,11.2", 1.5);
            outer.Opacity = lit >= 3 ? 1 : 0.3;
            mid.Opacity = lit >= 2 ? 1 : 0.3;
            inner.Opacity = lit >= 1 ? 1 : 0.3;
            return Box(outer, mid, inner, Solid("M6.9,13.6 A1.1,1.1 0 1 0 9.1,13.6 A1.1,1.1 0 1 0 6.9,13.6 Z"));
        }

        // Speaker with three sound waves by volume (each steps in on a change: Motion.Waves); an x when muted
        public static FrameworkElement Speaker(double volume)
        {
            var g = (Grid)SpeakerParts(volume);
            foreach (var p in g.Children.OfType<Path>()) { p.Data = p.Data.CloneCurrentValue(); p.Data.Transform = new TranslateTransform(-1, 0); } // (centred ink; the box stays)
            return g;
        }
        static FrameworkElement SpeakerParts(double volume)
        {
            Path body = Solid("M1.5,5.8 H4.3 L8.2,2.6 V13.4 L4.3,10.2 H1.5 Z");
            // (its ink runs 1.5 to 16.6: one unit right of the box's centre, so a pill or bubble looked heavier on its left)
            if (volume < 0.01) return Box(body, Line("M10.6,6.1 L14.4,9.9 M14.4,6.1 L10.6,9.9", 1.5));
            if (Style("sound", "waves") == "bars") // (three level bars by the volume)
            {
                var bars = new UIElement[4]; bars[0] = body;
                for (int i = 0; i < 3; i++) { double h = 4 + i * 3.2; bars[i + 1] = new Path { Data = new RectangleGeometry(new Rect(9.6 + i * 2.3, 8 - h / 2, 1.5, h), 0.75, 0.75), Fill = Theme.BarInk, Opacity = volume >= i / 3.0 + 0.01 ? 1 : 0.3 }; }
                return Box(bars);
            }
            Path near = Line("M10,6.5 A2.2,2.2 0 0 1 10,9.5", 1.5), mid = Line("M11.7,4.6 A4.5,4.5 0 0 1 11.7,11.4", 1.5), far = Line("M13.4,2.8 A6.8,6.8 0 0 1 13.4,13.2", 1.5);
            mid.Opacity = volume >= 0.34 ? 1 : 0.3;
            far.Opacity = volume >= 0.67 ? 1 : 0.3;
            return Box(body, near, mid, far);
        }

        public static FrameworkElement Bluetooth() { var g = Box(); Bluetooth(g); return g; }
        // (fills the bar's own Bluetooth grid in place: its ripples and pop hold on to that grid). Style "badge": the rune cut
        // out of a disc
        public static void Bluetooth(Grid g)
        {
            g.Children.Clear();
            if (Style("bt", "line") != "badge") { g.Children.Add(Line("M4.8,5 L11,11 L8,14 V2 L11,5 L4.8,11", 1.5)); return; }
            // The rune is a hole in the disc (the pill shows through), so it reads on the charcoal and the light pills alike
            var pen = new Pen(Brushes.Black, 1.3) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round };
            Geometry rune = Geometry.Parse("M5.6,5.9 L10.2,10.3 L8,12.5 V3.5 L10.2,5.7 L5.6,10.1").GetWidenedPathGeometry(pen);
            g.Children.Add(new Path { Data = Geometry.Combine(new EllipseGeometry(new Point(8, 8), 7.2, 7.2), rune, GeometryCombineMode.Exclude, null), Fill = Theme.BarInk });
        }

        // Focus: a crescent moon, drawn or solid (style "solid")
        public static FrameworkElement Moon()
        {
            const string d = "M10.2,1.8 A6.3,6.3 0 1 0 14.3,10.6 A5,5 0 0 1 10.2,1.8 Z";
            return Box(Style("focus", "line") == "solid" ? (UIElement)Solid(d) : Line(d, 1.5));
        }

        // Control Center as a grid of four rounded squares (style "grid"; the mock's two switches are MenuBar.Switches)
        public static FrameworkElement Grid4() { return Box(Line("M2,2.5 h4.5 v4.5 h-4.5 Z M9.5,2.5 h4.5 v4.5 h-4.5 Z M2,10 h4.5 v4.5 h-4.5 Z M9.5,10 h4.5 v4.5 h-4.5 Z", 1.4)); }

        // Recolours an icon made here (strokes and fills): Wi-Fi red or amber (Settings > General "Icon Colours")
        public static void Ink(UIElement icon, Brush b)
        {
            var g = icon as Panel; if (g == null) return;
            foreach (UIElement c in g.Children)
            {
                var p = c as Path; if (p == null) continue;
                if (p.Stroke != null) p.Stroke = b;
                if (p.Fill != null) p.Fill = b;
            }
        }

        public static FrameworkElement Chevron() { return Box(Line("M4,6.3 L8,10.1 L12,6.3", 1.5)); }
    }
}
