// FRIDAY: the assistant's place in the menu bar (a skeleton for now). It will be a small local model that can talk
// (voice: "Friday"), search the web, write emails and messages, and keep a memory of what you like. Until a model is
// picked, its panel says so. Switched off in Settings > Menu Bar.
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public static partial class Friday
    {
        public const string Name = "FRIDAY";

        // The menu bar icon or the hotkey calls FRIDAY. Her island is built in where it exists (a part kept out of this
        // repo); without it, the menu bar icon opens the panel below
        public static bool Summon() { if (!On) return true; bool done = false; Island(ref done); return done; }
        static partial void Island(ref bool done);

        // Spotlight's "Ask FRIDAY about ...": her island takes the text as if typed (without her island: the panel opens, as for Summon)
        public static bool Ask(string text) { if (!On) return false; bool done = false; AskText(text, ref done); if (!done) Summon(); return true; }
        static partial void AskText(string text, ref bool done);

        // Settings > FRIDAY > "FRIDAY" (friday_on): off = no menu bar icon, no M4 key, and nothing of hers running
        public static bool On { get { return Settings.On("friday_on", true); } }

        // Glass started, or FRIDAY switched on or off: her part (where it exists) starts or stops what follows the settings
        public static void Apply() { Applied(); }
        static partial void Applied();

        // FRIDAY's mark, "Halo": a ring left open at the top right, with her spark sitting in the gap. Shapes on a 24-unit
        // square, not a font glyph, so it stays sharp at any size; ink follows the theme (the bar's ink in the menu bar)
        public static FrameworkElement Logo(double size, Brush ink)
        {
            var ring = new PathFigure { StartPoint = new Point(19.52, 9.26) }; // 8 units round (12,12), from -20° the long way to -80°
            ring.Segments.Add(new ArcSegment(new Point(13.39, 4.12), new Size(8, 8), 0, true, SweepDirection.Clockwise, true));
            var pen = new Pen(Brushes.Black, 2.4) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
            var g = new GeometryGroup { FillRule = FillRule.Nonzero };
            g.Children.Add(new PathGeometry(new[] { ring }).GetWidenedPathGeometry(pen, 0.01, ToleranceType.Absolute));
            g.Children.Add(new EllipseGeometry(new Point(17.14, 5.87), 1.9, 1.9)); // the spark, at -50°
            var square = new Canvas { Width = 24, Height = 24 };
            square.Children.Add(new Path { Data = g, Fill = ink });
            return new Viewbox { Width = size, Height = size, Child = square, VerticalAlignment = VerticalAlignment.Center };
        }

        public static void Fill(Dropdown d)
        {
            d.Add(Dropdown.Header(Name, Logo(16, Theme.Primary)));
            d.Add(Dropdown.Info("FRIDAY is still in the workshop. No brain installed yet, so for now she just looks good."));
            d.Add(Dropdown.Info("Soon: talk to her, let her search the web, write your emails and messages, and remember what you like (and what you don't)."));
            var ask = new TextBox { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, Background = Theme.Fill, BorderBrush = Theme.Faint,
                                    Padding = new Thickness(8, 5, 8, 6), Margin = new Thickness(10, 8, 10, 6), IsEnabled = false, Text = "Ask " + Name + "…" };
            d.Add(ask);
        }
    }
}
