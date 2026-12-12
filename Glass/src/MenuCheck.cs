using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    // Self-check for the owner's menu rule: nothing touches the menu's edge and no text runs out. Every menu Glass opens is
    // built off screen (real data) and each visible piece is measured against the menu's padded bounds:
    //  - text, icons, sliders, switches: 12 px from the sides, 14 px from the top and bottom;
    //  - backgrounds that hold text (cards, chips, a highlighted row): 6 px from any edge (the row highlight's inset); a glow
    //    drawn round a tile: 2 px (it mustn't touch);
    //  - the bottom padding matches the top (within 3 px: the first and last thing seen, a card or a text);
    //  - a one-line text is cut only with "…" (never runs past its box or the menu), and a name never wraps;
    //  - the pieces of a row are centred on each other (within 1.5 px).
    static class MenuCheck
    {
        const double Side = 12, Ends = 14, Holder = 6, Centre = 1.5;

        // name, width, fill: every Dropdown menu, and each Control Center tile unfolded
        internal static List<Tuple<string, double, Action<Dropdown>>> Menus()
        {
            var l = new List<Tuple<string, double, Action<Dropdown>>>
            {
                M("wifi", 300, StatusMenus.WiFi), M("bluetooth", 280, StatusMenus.Bluetooth), M("battery", 280, StatusMenus.Battery),
                M("sound", 300, StatusMenus.Sound), M("calendar", 300, MonthMenu.Fill), M("focus", 300, Focus.Menu),
                M("logo", 300, LogoMenu.Fill), M("logo-recent", 300, d => Dropdown.PageSample(d, "Recent", LogoMenu.RecentFill)), M("pieces", 280, Pieces),
                M("cc", 340, d => ControlCenter.FillOpen(d, null)), M("nc", 380, SampleNotes), M("friday", 300, Friday.Fill),
                M("widgets", 830, WidgetGallery.Fill), M("tray_more", 6 * 38 + 28, TrayMore),
            };
            // (Friday's island card lives in a file that stays out of git: found by name, left out when the build has none, and
            // until Friday's engine exists: it's made on her first summon, and the card reads it)
            var island = Type.GetType("Glass.FridayIsland");
            var islandFill = island != null ? island.GetMethod("Fill", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Public, null, new[] { typeof(Dropdown) }, null) : null;
            var engine = island != null ? island.GetField("Engine") : null;
            if (islandFill != null && engine != null && engine.GetValue(null) != null) l.Add(M("friday-island", 320, d => islandFill.Invoke(null, new object[] { d })));
            foreach (string k in new[] { "wifi", "bt", "focus", "power", "studio", "sound", "b:appearance", "b:keyboard", "b:awake", "b:shot", "b:cast" })
            {
                string key = k;
                l.Add(M("cc-" + k.Replace(':', '-'), 340, d => ControlCenter.FillOpen(d, key)));
            }
            return l;
        }
        static Tuple<string, double, Action<Dropdown>> M(string n, double w, Action<Dropdown> f) { return Tuple.Create(n, w, f); }

        // Notification Center from a fixed set (the same every run, none of the owner's): a one-liner, a long body that wraps,
        // two from one app (a group), one from yesterday. The real list is put back before anything else can read it.
        static void SampleNotes(Dropdown d)
        {
            DateTime now = DateTime.Now;
            var notes = new List<Note>
            {
                new Note { Id = 9001, App = "Mail", Title = "Weekly summary", Body = "Short body.", When = now.AddMinutes(-2) },
                new Note { Id = 9002, App = "Messages", Title = "A message with a longer title than fits on one line of a card",
                    Body = "A long message body that goes on for several lines so the card has to wrap it more than once inside the panel.", When = now.AddMinutes(-9) },
                new Note { Id = 9003, App = "Messages", Title = "Second", Body = "Another one from the same app.", When = now.AddMinutes(-15) },
                new Note { Id = 9004, App = "Calendar", Title = "Yesterday's reminder", Body = "From the day before.", When = now.AddDays(-1) },
            };
            var was = Notify.Current;
            Notify.Current = notes;
            try { Notify.Center(d); }
            finally { Notify.Current = was; }
        }

        // The tray's "›› N" grid as MenuBar.ShowMore builds it, with six plain buttons in place of the tray icons
        // shortcut: a copy of MenuBar.FillMore's layout (that fill sets the live bar's moreDrop/moreButtons and needs a bar and hidden icons); keep the two in step
        static void TrayMore(Dropdown d)
        {
            var grid = new WrapPanel { Width = 6 * 38, Margin = new Thickness(4, -2, 4, 2) };
            for (int i = 0; i < 6; i++) grid.Children.Add(new Border { Width = 36, Height = 32, Margin = new Thickness(1), Child = new Rectangle { Width = 16, Height = 16, Fill = Theme.Primary } }); // (TrayButton: a 16 px icon, centred)
            d.Add(grid);
            d.Add(Dropdown.Info("Drag an icon onto the menu bar to keep it there, or off the bar into here to tuck it away."));
        }

        // The shared pieces with long text: a menu's names come from the user's networks, devices and apps
        static void Pieces(Dropdown d)
        {
            string longName = "A very long network or device name that goes on and on past the edge";
            d.Add(Dropdown.Header(longName, Dropdown.Switch(true, () => { })));
            d.Add(Dropdown.Section(longName));
            d.Add(Dropdown.Row("", longName, "Connected and secured with a long detail", true, () => { }));
            d.Add(Dropdown.Row("", longName, null, false, () => { }, "pieces", false));
            d.Add(Dropdown.Line());
            d.Add(new PillSlider("") { Height = 24, Margin = new Thickness(8, 2, 8, 8) });
            d.Add(Dropdown.Link(longName + "…", "ms-settings:"));
        }

        public static string Check()
        {
            // (a sample's fill resets the live Control Center's statics and its close runs the fill's clean-up: never with a menu open)
            if (Dropdown.Current != null) return "SKIP menu edges: a menu is open";
            var bad = new List<string>();
            int menus = 0;
            foreach (var m in Menus())
            {
                List<string> p;
                try { p = Measure(m.Item1, m.Item2, m.Item3); menus++; }
                catch (Exception e) { p = new List<string> { m.Item1 + ": couldn't build (" + e.GetType().Name + ": " + e.Message + ")" }; }
                bad.AddRange(p);
            }
            string glass;
            try { var g = GlassMenu.Sample(); bad.AddRange(Problems("app-menu", g.Item1, g.Item2)); menus++; }
            catch (Exception e) { bad.Add("app-menu: couldn't build (" + e.GetType().Name + ")"); }
            // (and it still sees problems: a text 2 px from the edge, one running out of its box with no "…", a row's icon off centre)
            var probe = new StackPanel { Margin = new Thickness(2, 2, 2, 2) };
            probe.Children.Add(new TextBlock { Text = "Too close", FontSize = 13 });
            probe.Children.Add(new TextBlock { Text = "A text far too long for this narrow menu, cut with no ellipsis", FontSize = 13, Margin = new Thickness(12, 14, 12, 14) });
            var row = new DockPanel { Height = 30, Margin = new Thickness(12, 0, 12, 14) };
            var dot = new Ellipse { Width = 10, Height = 10, Fill = Brushes.Gray, VerticalAlignment = VerticalAlignment.Top };
            DockPanel.SetDock(dot, System.Windows.Controls.Dock.Left); row.Children.Add(dot); row.Children.Add(new TextBlock { Text = "x", FontSize = 13, VerticalAlignment = VerticalAlignment.Center });
            probe.Children.Add(row);
            List<string> seen = Problems("probe", probe, 160);
            var missed = new[] { "probe: a 9-char text", "probe: a 62-char text", "off its row's centre" }.Where(k => !seen.Any(x => x.Contains(k))).ToList();
            if (missed.Count > 0) bad.Add("the check itself missed a planted problem: " + string.Join(", ", missed) + " (it found: " + string.Join(" | ", seen) + ")");
            glass = bad.Count == 0 ? "" : ": " + string.Join("; ", bad.Take(6)) + (bad.Count > 6 ? "; … " + (bad.Count - 6) + " more" : "");
            return (bad.Count == 0 ? "PASS" : "FAIL") + " menu edges (" + menus + " menus: 12/14 px padding, no text running out, rows centred)" + glass;
        }

        // All the problems of one menu (each "menu: what, where")
        internal static List<string> Measure(string name, double width, Action<Dropdown> fill)
        {
            var d = Dropdown.Sample(width);
            try
            {
                fill(d);
                return Problems(name, d.Body, width);
            }
            finally { Dropdown.Unsample(d); }
        }

        internal static List<string> Problems(string name, FrameworkElement root, double width)
        {
            root.Measure(new Size(width, double.PositiveInfinity));
            root.Arrange(new Rect(0, 0, width, root.DesiredSize.Height));
            root.UpdateLayout();
            double w = width, h = root.DesiredSize.Height;
            Vector o = VisualTreeHelper.GetOffset(root); // (its margin: the menu's edge is outside it)
            var bad = new List<string>();
            double top = double.MaxValue, bottom = double.MinValue;
            Walk(root, root, o, w, h, Rect.Empty, name, bad, ref top, ref bottom);
            if (top != double.MaxValue)
            {
                double under = h - bottom;
                if (Math.Abs(under - top) > 3) bad.Add(name + ": bottom padding " + under.ToString("F0") + " px, top " + top.ToString("F0"));
            }
            return bad;
        }

        // clip: what an ancestor's clip lets show (a slider's fill slides under its rounded clip), in the menu's space; Empty = none
        static void Walk(Visual v, FrameworkElement root, Vector o, double w, double h, Rect clip, string name, List<string> bad, ref double top, ref double bottom)
        {
            var e = v as FrameworkElement;
            if (e != null)
            {
                if (e.Visibility != Visibility.Visible || e.Opacity < 0.05) return;
                if (e.HasAnimatedProperties || (e.RenderTransform != null && e.RenderTransform.HasAnimatedProperties)) return; // (mid-move or mid-fade: a tile growing from its old size, a passing frame; with no clock off screen it stays at its start)
                if (e != root && e.ActualWidth > 0 && e.ActualHeight > 0)
                {
                    Rect r = e.TransformToAncestor(root).TransformBounds(new Rect(e.RenderSize));
                    r.Offset(o);
                    if (e.Clip != null || e.ClipToBounds)
                    {
                        Rect c = e.TransformToAncestor(root).TransformBounds(e.Clip != null ? e.Clip.Bounds : new Rect(e.RenderSize)); c.Offset(o);
                        clip = clip.IsEmpty ? c : Rect.Intersect(clip, c);
                    }
                    var tb = e as TextBlock;
                    if (tb != null && !string.IsNullOrEmpty(tb.Text)) r = TextRect(tb, r, root, o);
                    if (!clip.IsEmpty) r = Rect.Intersect(r, clip);
                    bool painted = !r.IsEmpty && r.Width > 0.5 && Painted(e), holder = painted && Holds(e);
                    if (painted)
                    {
                        var rim = e as Border; // (a glow: an outline drawn outside a tile, not clickable; it only mustn't touch the edge)
                        bool glow = rim != null && !e.IsHitTestVisible && !Seen(rim.Background) && rim.Child == null;
                        double side = glow ? 2 : holder ? Holder : Side, end = glow ? 2 : holder ? Holder : Ends;
                        if (r.Left < side - 0.5 || r.Right > w - side + 0.5 || r.Top < end - 0.5 || r.Bottom > h - end + 0.5)
                            bad.Add(string.Format(CultureInfo.InvariantCulture, "{0}: {1} at {2:F0},{3:F0} {4:F0}x{5:F0} is within {6:F0} px of the edge", name, Describe(e), r.Left, r.Top, r.Width, r.Height,
                                Math.Min(Math.Min(r.Left, w - r.Right), Math.Min(r.Top, h - r.Bottom))));
                        top = Math.Min(top, r.Top); bottom = Math.Max(bottom, r.Bottom); // (cards and chips too: what the eye sees first and last)
                    }
                    var t = e as TextBlock;
                    if (t != null && !string.IsNullOrEmpty(t.Text) && !r.IsEmpty) TextFits(t, r, root, o, name, bad);
                    var dp = e as DockPanel;
                    if (dp != null) Centred(dp, name, bad);
                }
            }
            int n = VisualTreeHelper.GetChildrenCount(v);
            for (int i = 0; i < n; i++) Walk((Visual)VisualTreeHelper.GetChild(v, i), root, o, w, h, clip, name, bad, ref top, ref bottom);
        }

        // Where a text really is: a one-line text left in a wide box ends where its letters end; a turned one (a "›" pointing
        // down) is measured by its ink, not its turned line box
        static Rect TextRect(TextBlock t, Rect box, FrameworkElement root, Vector o)
        {
            var ft = Formatted(t);
            if (t.RenderTransform != null && t.RenderTransform != Transform.Identity && !(t.RenderTransform is TranslateTransform))
            {
                Rect ink = ft.BuildGeometry(new Point(t.Padding.Left, t.Padding.Top)).Bounds;
                if (ink.IsEmpty) return box;
                Rect r = t.TransformToAncestor(root).TransformBounds(ink); r.Offset(o);
                return r;
            }
            if (t.TextWrapping != TextWrapping.NoWrap || ft.Width >= box.Width) return box;
            double x = t.TextAlignment == TextAlignment.Right ? box.Right - ft.Width : t.TextAlignment == TextAlignment.Center ? box.Left + (box.Width - ft.Width) / 2 : box.Left;
            return new Rect(x, box.Top, ft.Width, box.Height);
        }
        static FormattedText Formatted(TextBlock t)
        {
            return new FormattedText(t.Text, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, new Typeface(t.FontFamily, t.FontStyle, t.FontWeight, t.FontStretch), t.FontSize, Brushes.Black, 1.0);
        }

        static bool Painted(FrameworkElement e)
        {
            var t = e as TextBlock; if (t != null) return !string.IsNullOrWhiteSpace(t.Text);
            var img = e as Image; if (img != null) return img.Source != null;
            var s = e as Shape; if (s != null) return Seen(s.Fill) || (Seen(s.Stroke) && s.StrokeThickness > 0);
            var b = e as Border; if (b != null) return Seen(b.Background) || (Seen(b.BorderBrush) && b.BorderThickness.Left > 0);
            var p = e as Panel; if (p != null) return Seen(p.Background);
            return false;
        }
        static bool Seen(Brush b)
        {
            if (b == null) return false;
            var s = b as SolidColorBrush;
            return s == null ? b.Opacity > 0.03 : s.Color.A > 8 && b.Opacity > 0.03;
        }
        // A background that holds text or a picture (a card, a chip, a lit row): it may come closer to the edge than its content
        static bool Holds(FrameworkElement e)
        {
            int n = VisualTreeHelper.GetChildrenCount(e);
            for (int i = 0; i < n; i++)
            {
                var c = VisualTreeHelper.GetChild(e, i);
                if (c is TextBlock || c is Image) return true;
                var f = c as FrameworkElement;
                if (f != null && Holds(f)) return true;
            }
            return false;
        }

        static string Describe(FrameworkElement e)
        {
            var t = e as TextBlock;
            if (t != null) return "a " + t.Text.Length + "-char text"; // (never the text itself: menus hold the owner's notifications, networks and files)
            var p = VisualTreeHelper.GetParent(e) as FrameworkElement;
            return e.GetType().Name + (p != null ? " in " + p.GetType().Name : "");
        }

        // One-line text: cut only with "…" and only inside its box; a wrapped name (not a note) is a problem too
        static void TextFits(TextBlock t, Rect r, FrameworkElement root, Vector o, string name, List<string> bad)
        {
            var ft = Formatted(t);
            if (t.TextWrapping == TextWrapping.NoWrap)
            {
                if (ft.Width > t.ActualWidth + 0.5 && t.TextTrimming == TextTrimming.None) bad.Add(name + ": " + Describe(t) + " runs out of its box (no …)");
                var box = VisualTreeHelper.GetParent(t) as FrameworkElement;
                if (box != null && !(box is Canvas) && t.RenderTransform == Transform.Identity)
                {
                    Rect br = box.TransformToAncestor(root).TransformBounds(new Rect(box.RenderSize)); br.Offset(o);
                    if (r.Right > br.Right + 0.5 || r.Left < br.Left - 0.5) bad.Add(name + ": " + Describe(t) + " is cut by its box");
                }
            }
            else if (t.ActualHeight > ft.Height * 1.6 && t.Foreground != Theme.Secondary && name != "nc") // (grey notes may wrap; names may not; a notification's title and body wrap by design)
                bad.Add(name + ": " + Describe(t) + " wraps onto " + Math.Round(t.ActualHeight / ft.Height) + " lines");
        }

        // A row with more than one line of text: a text that wraps, or one text under another
        static bool MultiLine(DockPanel dp)
        {
            var texts = new List<Rect>();
            var stack = new Stack<DependencyObject>(); stack.Push(dp);
            while (stack.Count > 0)
            {
                var v = stack.Pop();
                var t = v as TextBlock;
                if (t != null && !string.IsNullOrEmpty(t.Text) && t.Visibility == Visibility.Visible && t.ActualHeight > 0) // (not IsVisible: false in the never-shown sample)
                {
                    if (t.ActualHeight > Formatted(t).Height * 1.6) return true;
                    texts.Add(t.TransformToAncestor(dp).TransformBounds(new Rect(t.RenderSize)));
                }
                for (int i = 0; i < VisualTreeHelper.GetChildrenCount(v); i++) stack.Push(VisualTreeHelper.GetChild(v, i));
            }
            return texts.Any(a => texts.Any(b => b.Top >= a.Bottom - 1));
        }

        // The pieces side by side in a row are centred on each other (an icon, a name, a detail, a switch)
        static void Centred(DockPanel dp, string name, List<string> bad)
        {
            if (name == "nc" && MultiLine(dp)) return; // (a notification card: its icon sits at the top beside a stacked title and body)
            double mid = dp.ActualHeight / 2;
            foreach (UIElement c in dp.Children)
            {
                var k = DockPanel.GetDock(c);
                if (k == System.Windows.Controls.Dock.Top || k == System.Windows.Controls.Dock.Bottom) return; // (a stacked panel, not a row)
            }
            foreach (UIElement c in dp.Children)
            {
                var f = c as FrameworkElement;
                if (f == null || f.Visibility != Visibility.Visible || f.ActualHeight <= 0) continue;
                if (f.ActualHeight >= dp.ActualHeight - 1) continue;
                Point p = f.TranslatePoint(new Point(0, f.ActualHeight / 2), dp);
                if (Math.Abs(p.Y - mid) > Centre && f.RenderTransform == Transform.Identity)
                    bad.Add(string.Format(CultureInfo.InvariantCulture, "{0}: {1} sits {2:F1} px off its row's centre", name, Describe(f), p.Y - mid));
            }
        }
    }
}
