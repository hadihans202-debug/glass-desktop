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

        // Wi-Fi fan: arcs beyond the signal strength are faint. bars -1 = wired, -2 = not connected
        public static FrameworkElement Wifi(int bars)
        {
            if (bars == -1) return Box(Line("M4.5,2.5 H11.5 V8.5 H4.5 Z M8,8.5 V13.5 M3.5,13.5 H12.5", 1.4)); // wired
            int lit = bars < 0 ? 0 : bars <= 1 ? 1 : bars <= 3 ? 2 : 3;
            Path outer = Line("M1.6,6.4 A9,9 0 0 1 14.4,6.4", 1.6), mid = Line("M3.9,8.9 A5.8,5.8 0 0 1 12.1,8.9", 1.6), inner = Line("M6.1,11.2 A2.7,2.7 0 0 1 9.9,11.2", 1.6);
            outer.Opacity = lit >= 3 ? 1 : 0.3;
            mid.Opacity = lit >= 2 ? 1 : 0.3;
            inner.Opacity = lit >= 1 ? 1 : 0.3;
            return Box(outer, mid, inner, Solid("M6.9,13.6 A1.1,1.1 0 1 0 9.1,13.6 A1.1,1.1 0 1 0 6.9,13.6 Z"));
        }

        // Speaker with sound waves by volume; an x when muted
        public static FrameworkElement Speaker(double volume)
        {
            Path body = Solid("M1.5,5.8 H4.3 L8.2,2.6 V13.4 L4.3,10.2 H1.5 Z");
            if (volume < 0.01) return Box(body, Line("M10.6,6.1 L14.4,9.9 M14.4,6.1 L10.6,9.9", 1.5));
            Path near = Line("M10.4,5.6 A3.5,3.5 0 0 1 10.4,10.4", 1.5), far = Line("M12.5,3.4 A6.4,6.4 0 0 1 12.5,12.6", 1.5);
            far.Opacity = volume >= 0.5 ? 1 : 0.3;
            return Box(body, near, far);
        }

        public static FrameworkElement Bluetooth() { return Box(Line("M4.8,5 L11,11 L8,14 V2 L11,5 L4.8,11", 1.4)); }

        public static FrameworkElement Chevron() { return Box(Line("M4,6.3 L8,10.1 L12,6.3", 1.6)); }
    }
}
