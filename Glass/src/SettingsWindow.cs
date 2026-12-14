// Glass Settings: one glass window like macOS System Settings: a sidebar (Glass, search, the pages in groups with coloured
// icons) on the left, the page's settings in rounded cards on the right.
// Every control calls the same code the menus call (App.Apply, Appearance, GlassWindow.SetTint, MenuBar.PinTray,
// Focus.Mode...), so a switch here does exactly what the menu item did and nothing new is saved.
// It stays open when it loses focus (a prompt or menu it opens takes the focus); Esc or the red dot closes it.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace Glass
{
    public partial class SettingsWindow : GlassWindow
    {
        // Sections built in from a part kept out of this repo (where it exists): added to the sidebar, filled below
        partial void MoreSections(System.Collections.Generic.List<string[]> list);
        partial void FillMore(string section);
        partial void MoreRows(string section, StackPanel side); // rows under a section's own row in the sidebar
        partial void MoreTitle(ref string title);
        static SettingsWindow current;
        static string last = Settings.Get("settings_page", "General"); // the page open last time (kept across restarts)
        // name, glyph, tile colour (white glyphs on coloured tiles read on dark and light glass alike), group, subtitle.
        // A group label shows where the group changes; FRIDAY's row (MoreSections, before About) has none: it joins System
        static readonly string[][] Sections =
        {
            new[] { "General", "", "#8E8E93", "Look", "Keyboard light, sounds and search" },
            new[] { "Appearance", "", "#0A84FF", "Look", "Light or dark, the glass's strength and colour, icon colours" },
            new[] { "Animations", "", "#FF2D55", "Look", "How things open, close and move" },
            new[] { "Menu Bar", "", "#0A84FF", "Bar and Dock", "What the bar shows and how it behaves" },
            new[] { "Dock", "", "#5E5CE6", "Bar and Dock", "Size, position and magnification" },
            new[] { "Desktop and Widgets", "", "#30B0C7", "Bar and Dock", "Widgets, the wallpaper click and screen time" },
            new[] { "Hot Corners", "", "#64D2FF", "Bar and Dock", "Hold the mouse in a corner of the screen" },
            new[] { "Notifications", "", "#FF3B30", "Alerts", "Banners and Do Not Disturb" },
            new[] { "Focus", "", "#5856D6", "Alerts", "Quiet modes and the apps they let through" },
            new[] { "Live Activities", "", "#FF9F0A", "Alerts", "What the Now Bar shows" },
            new[] { "Calendar", "", "#FF9500", "Alerts", "Google Calendar in the bar, the Now Bar and widgets" },
            new[] { "Battery and Power", "", "#34C759", "System", "Keep awake, Auto appearance and graphics memory" },
            new[] { "Keyboard Shortcuts", "", "#8E8E93", "System", "Off: the keys go to the app in front, as without Glass" },
            new[] { "About", "", "#8E8E93", "System", "Version, logs and restarting Glass" },
        };
        // Old page names (other code, saved settings) and where they live now
        static readonly string[][] Moved = { new[] { "Widgets", "Desktop and Widgets" }, new[] { "Desktop", "Desktop and Widgets" }, new[] { "Battery", "Battery and Power" } };
        // Smooth page changes: every page is built once into its own scroller and kept (only the open one is visible), so a
        // page change only shows a page that's already laid out and plays transforms and opacity. A change rebuilds the open
        // page now; the others are marked stale and rebuilt while the window is idle, never during an animation.
        class Page
        {
            public ScrollViewer Scroll;
            public StackPanel Panel;
            public bool Stale;
            public System.Collections.Generic.List<Action> Resets = new System.Collections.Generic.List<Action>();
            public System.Collections.Generic.List<string[]> Rows = new System.Collections.Generic.List<string[]>(); // page, title, caption (search)
        }
        readonly System.Collections.Generic.Dictionary<string, Page> built = new System.Collections.Generic.Dictionary<string, Page>();
        readonly Grid pages = new Grid();
        StackPanel side = new StackPanel(), pane; // pane: the page being built, else the open one
        string page;                              // the page being built
        System.Collections.Generic.List<Action> resets = new System.Collections.Generic.List<Action>(); // the page being built's "Reset" actions
        static System.Collections.Generic.List<string[]> rowSink; // the page being built's rows (Row / Header add to it)
        readonly TextBox search = new TextBox();
        readonly bool narrow; // a small screen: the sidebar shows its icons only
        bool closing, confirmIslands, confirmReset, away;
        string glowRow; // a search result picked: that row glows once its page shows
        readonly System.Collections.Generic.Dictionary<string, Border> sideRows = new System.Collections.Generic.Dictionary<string, Border>();
        readonly System.Collections.Generic.Dictionary<string, TextBlock> sideLabels = new System.Collections.Generic.Dictionary<string, TextBlock>();
        // The sidebar's highlight: one accent pill under the rows that glides (TranslateTransform) to the open page
        readonly Grid sideGrid = new Grid();
        readonly Border lit = new Border { CornerRadius = new CornerRadius(7), Background = Theme.Accent, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, IsHitTestVisible = false };
        readonly TranslateTransform litMove = new TranslateTransform();
        DateTime calmAt; // pages aren't built in the background before this (an animation is playing)
        Border lookPreview; // Appearance: redrawn while the Glass slider moves

        // section: a sidebar name or its start ("dock", "battery"); null = the one shown last
        public static void Open(string section = null)
        {
            if (section != null)
            {
                string[] m = Moved.FirstOrDefault(x => x[0].Equals(section, StringComparison.OrdinalIgnoreCase));
                if (m != null) section = m[1];
                last = Sections.Select(s => s[0]).FirstOrDefault(n => n.StartsWith(section, StringComparison.OrdinalIgnoreCase)) ?? last;
            }
            if (current == null || current.closing) { var w = new SettingsWindow(); w.Closed += (s, e) => { if (current == w) current = null; }; current = w; current.Build(); w.Show(); } // (one still fading out is left to close)
            else { current.confirmIslands = current.confirmReset = false; current.Build(); }
            Native.TakeForeground(current.Handle); // (Windows lets Glass take the foreground from a menu click)
            current.Activate();
        }

        // --perf: a page change as a click makes it
        public static void PerfGo(string name) { if (current != null) current.Go(name); }
        public static void PerfClose() { if (current != null) current.Dismiss(); }

        SettingsWindow()
        {
            GpuSeeThrough = true; // drawn see-through by the GPU, as the menus are (a big layered window was copied by the CPU every frame)
            CacheGlass = true; // (pages slide over still glass: the shader isn't run again every frame)
            GpuMemory.Used = true; // (--perf: 102 MB private before opening, 207 MB 2.5 s after closing: its pool is freed like the Apps grid's)
            Radius = 18;
            Milk = -0.4; // as dark as the Games window: small text stays readable over busy apps
            Soften = 12;
            Rect work = SystemParameters.WorkArea;
            double w = Math.Min(820, work.Width - 40), h = Math.Min(560, work.Height - 40);
            narrow = w < 760;
            GlassWidth = w;
            Height = h + 2 * Shadow;
            Root.Height = h;
            Left = work.Left + (work.Width - Width) / 2;
            Top = work.Top + (work.Height - Height) / 2;

            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(narrow ? 62 : 200) });
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            // Sidebar: a shade darker, rounded on the left only so it follows the glass's corners
            var bar = new DockPanel();
            var lights = new StackPanel { Orientation = Orientation.Horizontal, Height = 46, Margin = new Thickness(18, 0, 0, 0), Background = Brushes.Transparent };
            var red = new Ellipse { Width = 12, Height = 12, Fill = Tile("#FF5F57"), Cursor = Cursors.Hand, ToolTip = "Close" };
            red.MouseLeftButtonUp += (s, e) => Dismiss();
            lights.Children.Add(red);
            for (int i = 0; !narrow && i < 2; i++) lights.Children.Add(new Ellipse { Width = 12, Height = 12, Fill = Theme.FillHover2, Margin = new Thickness(8, 0, 0, 0) }); // (no minimize / zoom here)
            lights.MouseLeftButtonDown += (s, e) => { if (e.Source == lights) DragMove(); };
            DockPanel.SetDock(lights, System.Windows.Controls.Dock.Top);
            bar.Children.Add(lights);
            if (!narrow)
            {
                var head = AppHeader();
                DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);
                bar.Children.Add(head);
                var box = SearchBox();
                DockPanel.SetDock(box, System.Windows.Controls.Dock.Top);
                bar.Children.Add(box);
            }
            lit.RenderTransform = litMove;
            sideGrid.Children.Add(lit);
            sideGrid.Children.Add(side);
            bar.Children.Add(Theme.Smooth(Theme.Rubber(new ScrollViewer { Content = sideGrid, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly }))); // (scrolls when it's taller than the window)
            grid.Children.Add(new Border { Background = Theme.Fill, CornerRadius = new CornerRadius(Radius, 0, 0, Radius), Child = bar });
            Grid.SetColumn(pages, 1);
            grid.Children.Add(pages);
            Root.Children.Add(grid);

            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => away = true;
            Activated += (s, e) => { if (!away) return; away = false; Build(); }; // back from a prompt or Control Center: show what's true now
            LocationChanged += (s, e) => QueueBackdrop(); // dragged: read the glass at its new spot
            Closed += (s, e) => { if (Settings.Get("settings_page", "") != last) Settings.Set("settings_page", last); };
            Loaded += (s, e) => { calmAt = DateTime.UtcNow.AddMilliseconds(700); PlaceLit(false); SpringIn(0.95); PrebuildLater(); }; // (the highlight needs the rows laid out on screen)
        }

        // A page's scroller. The wheel scrolls the page, even over a slider or a text box (a slider took it: scrolling past one changed it)
        ScrollViewer Scroller()
        {
            var scroll = Theme.Rubber(new ScrollViewer { VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.VerticalOnly, Visibility = Visibility.Hidden });
            scroll.PreviewMouseWheel += (s, e) =>
            {
                for (var d = e.OriginalSource as DependencyObject; d != null && d != scroll; d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d))
                    if (d is PillSlider || d is TextBox) { scroll.ScrollToVerticalOffset(scroll.VerticalOffset - e.Delta * 0.4); e.Handled = true; return; }
            };
            return Theme.Smooth(scroll);
        }

        // Esc closes (or clears the search first); Ctrl+F searches; Up / Down move between pages
        void OnKey(object s, KeyEventArgs e)
        {
            bool inSearch = search.IsKeyboardFocusWithin;
            if (e.Key == Key.Escape)
            {
                if (inSearch && search.Text.Length > 0) search.Text = ""; else Dismiss();
                e.Handled = true;
            }
            else if (e.Key == Key.F && Keyboard.Modifiers == ModifierKeys.Control && !narrow) { search.Focus(); search.SelectAll(); e.Handled = true; }
            else if (e.Key == Key.Enter && inSearch && search.Text.Trim().Length > 0)
            {
                string[] hit = Hits().FirstOrDefault();
                if (hit != null) Pick(hit);
                e.Handled = true;
            }
            else if ((e.Key == Key.Up || e.Key == Key.Down) && search.Text.Trim().Length == 0 && !(Keyboard.FocusedElement is TextBox && !inSearch))
            {
                var all = AllSections();
                int i = all.FindIndex(x => x[0] == last) + (e.Key == Key.Down ? 1 : -1);
                if (i >= 0 && i < all.Count) Go(all[i][0]);
                e.Handled = true;
            }
        }

        void Dismiss()
        {
            if (closing) return;
            closing = true;
            SpringOut(0.97, Close);
        }

        System.Collections.Generic.List<string[]> AllSections() { var all = Sections.ToList(); MoreSections(all); return all; }

        // Show what's true now (opening, back from a prompt, after a change): the open page and the sidebar rebuilt at
        // once, the other pages rebuilt while the window is idle
        void Build()
        {
            var all = AllSections();
            if (!all.Any(s => s[0] == last)) last = "General"; // (a page that's gone, or FRIDAY's without her part)
            foreach (Page p in built.Values) p.Stale = true; // (rebuilt when shown: Ready)
            double offset = built.ContainsKey(last) ? built[last].Scroll.VerticalOffset : 0;
            ListSide(all);
            Show(last, false);
            built[last].Scroll.ScrollToVerticalOffset(offset); // (a switch flipped halfway down stays in view)
            PrebuildLater();
        }

        // To another page: built already (or now, before anything moves); the highlight glides and the page slides in
        void Go(string name)
        {
            if (name == last) { Show(last, false); return; }
            string was = last;
            if (built.ContainsKey(was) && (confirmIslands || confirmReset)) built[was].Stale = true; // (its question goes away)
            confirmIslands = confirmReset = false;
            last = name; // (saved once, on close: a save on every click wrote the settings file before the slide)
            bool rich = Motion.Rich("settings_page");
            if (!Sections.Any(s => s[0] == name) || !Sections.Any(s => s[0] == was)) ListSide(AllSections()); // (FRIDAY's sub-pages show under her row only while she's open)
            else Mark(was, name);
            Show(name, rich);
            PlaceLit(rich && Motion.Style("settings_page") == 0);
            calmAt = DateTime.UtcNow.AddMilliseconds(rich ? Motion.Ms("settings_page", 300) + 400 : 0);
        }

        // The page, ready (built or rebuilt now if stale) and the only one showing; animate: the page change plays
        void Show(string name, bool animate)
        {
            Page p = Ready(name);
            foreach (Page q in built.Values) q.Scroll.Visibility = q == p ? Visibility.Visible : Visibility.Hidden;
            pane = p.Panel;
            if (animate)
            {
                // another page (Settings > Animations "Settings pages"): it slides in 16 px and fades in, after the highlight's glide
                bool glide = Motion.Style("settings_page") == 0;
                Motion.Stagger(p.Panel.Children.Cast<UIElement>(), "settings_page", 16, glide ? 300 : 280, 0, glide ? 60 : 0, true);
            }
            Glow(animate);
        }

        Page Ready(string name)
        {
            Page p;
            if (!built.TryGetValue(name, out p) || p.Stale)
            {
                p = BuildPage(name);
                pages.UpdateLayout(); // (laid out now, before the page change starts)
            }
            return p;
        }

        // Fills one page into its own panel (it shows when Show makes it visible)
        Page BuildPage(string name)
        {
            Page p;
            if (!built.TryGetValue(name, out p)) { p = new Page { Scroll = Scroller() }; pages.Children.Add(p.Scroll); built[name] = p; }
            StackPanel keepPane = pane;
            string keepPage = page;
            var keepResets = resets;
            var keepRows = rowSink;
            var panel = new StackPanel { Margin = new Thickness(26, 16, 26, 20) };
            pane = panel; page = name; resets = p.Resets = new System.Collections.Generic.List<Action>(); rowSink = p.Rows = new System.Collections.Generic.List<string[]>();
            try
            {
                string[] me = AllSections().FirstOrDefault(s => s[0] == name);
                string heading = name;
                if (name == last) MoreTitle(ref heading);
                rowSink.Add(new[] { name, name, me != null && me.Length > 4 ? me[4] : "" });
                var title = Dropdown.Text(heading, 22, Theme.Primary, true);
                title.FontFamily = Theme.Display;
                title.Margin = new Thickness(2, 6, 0, 2);
                title.Background = Brushes.Transparent;
                title.MouseLeftButtonDown += (s, e) => DragMove();
                pane.Children.Add(title);
                var sub = Dropdown.Text(heading == name && me != null && me.Length > 4 ? me[4] : " ", 12, Theme.Secondary, false);
                sub.Margin = new Thickness(3, 0, 0, 16);
                sub.TextTrimming = TextTrimming.CharacterEllipsis;
                pane.Children.Add(sub);
                Fill();
                ResetLink();
            }
            catch (Exception e) { Log.Write(e); }
            finally { pane = keepPane; page = keepPage; resets = keepResets; rowSink = keepRows; }
            p.Panel = panel;
            p.Scroll.Content = panel;
            p.Stale = false;
            if (name == last) pane = panel;
            return p;
        }

        // While idle (no animation playing), the next page not built yet or stale is built: one at a time, so the window
        // never stalls. FRIDAY's pages are built when they open (her part does its own loading)
        bool prebuilding;
        void PrebuildLater()
        {
            if (prebuilding || closing || !IsLoaded) return; // (Loaded starts it)
            prebuilding = true;
            double wait = (calmAt - DateTime.UtcNow).TotalMilliseconds;
            if (wait > 0)
            {
                var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(wait) };
                t.Tick += (s, e) => { t.Stop(); prebuilding = false; PrebuildLater(); };
                t.Start();
                return;
            }
            Dispatcher.BeginInvoke(new Action(() =>
            {
                prebuilding = false;
                if (closing || !IsLoaded) return;
                if (DateTime.UtcNow < calmAt) { PrebuildLater(); return; }
                string next = Sections.Select(s => s[0]).FirstOrDefault(n => !built.ContainsKey(n)); // (only pages never built: a stale one is rebuilt when it's shown, so a change doesn't rebuild 13 hidden pages)
                if (next == null) return;
                BuildPage(next);
                PrebuildLater();
            }), System.Windows.Threading.DispatcherPriority.ApplicationIdle);
        }

        // ---------------------------------------------------------- the sidebar

        // Glass's own icon, its name, and whether it's up to date (Updater)
        FrameworkElement AppHeader()
        {
            var dp = new DockPanel { Margin = new Thickness(16, 0, 12, 12), Background = Brushes.Transparent };
            // Glass's logo: the menu bar's rounded square, white on a blue tile (Glass.exe has no icon of its own: its icon was Windows' blank default)
            var tile = new LinearGradientBrush(Color.FromRgb(0x5A, 0xB4, 0xFF), Color.FromRgb(0x0A, 0x5C, 0xE0), 90); tile.Freeze();
            var square = new Border { Width = 34, Height = 34, CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 0, 10, 0), Background = tile };
            square.Child = new Border { Width = 19, Height = 14, CornerRadius = new CornerRadius(4.5), Background = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            dp.Children.Add(square);
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text("Glass", 14, Theme.Primary, true));
            string when = File.GetLastWriteTime(Process.GetCurrentProcess().MainModule.FileName).ToString("d MMM yyyy", System.Globalization.CultureInfo.CurrentCulture);
            text.Children.Add(Dropdown.Text(Updater.Waiting ? "Update waiting · " + when : "Up to date · " + when, 11, Theme.Secondary, false));
            dp.Children.Add(text);
            dp.MouseLeftButtonDown += (s, e) => DragMove();
            return dp;
        }

        // "Search settings": every page's rows by title and description; Enter or a click opens the page and lights the row
        FrameworkElement SearchBox()
        {
            search.Background = Brushes.Transparent;
            search.BorderThickness = new Thickness(0);
            search.Foreground = Theme.Primary;
            search.CaretBrush = Theme.Primary;
            search.FontSize = 12.5;
            search.VerticalContentAlignment = VerticalAlignment.Center;
            var hint = Dropdown.Text("Search settings", 12.5, Theme.Secondary, false);
            hint.IsHitTestVisible = false;
            hint.Margin = new Thickness(2, 0, 0, 0);
            hint.VerticalAlignment = VerticalAlignment.Center;
            search.TextChanged += (s, e) => { hint.Visibility = search.Text.Length > 0 ? Visibility.Collapsed : Visibility.Visible; ListSide(AllSections()); };
            var field = new Grid();
            field.Children.Add(hint);
            field.Children.Add(search);
            var dp = new DockPanel();
            var glass = Dropdown.Glyph("", 11, Theme.Secondary);
            glass.Margin = new Thickness(0, 0, 6, 0);
            glass.VerticalAlignment = VerticalAlignment.Center;
            dp.Children.Add(glass);
            dp.Children.Add(field);
            return new Border { Height = 28, Margin = new Thickness(12, 0, 12, 10), Padding = new Thickness(9, 0, 8, 0), CornerRadius = new CornerRadius(8), Background = Theme.FillHover, Child = dp, ToolTip = "Ctrl+F" };
        }

        void ListSide(System.Collections.Generic.List<string[]> all)
        {
            side.Children.Clear();
            sideRows.Clear();
            sideLabels.Clear();
            if (search.Text.Trim().Length > 0)
            {
                var hits = Hits().ToList();
                if (hits.Count == 0) side.Children.Add(GroupLabel("No results"));
                foreach (string[] r in hits) side.Children.Add(Hit(r));
                lit.Visibility = Visibility.Collapsed;
                return;
            }
            string group = null;
            foreach (string[] s in all)
            {
                if (!narrow && s.Length > 3 && s[3] != group) { group = s[3]; side.Children.Add(GroupLabel(group)); }
                side.Children.Add(SideRow(s));
                if (!narrow) MoreRows(s[0], side);
            }
            sideGrid.UpdateLayout(); // (the highlight needs the rows' places)
            PlaceLit(false);
        }

        // The highlight to the open page's row: at once, or gliding there (Bouncy, settled; transform only)
        void PlaceLit(bool glide)
        {
            Border row;
            if (!sideRows.TryGetValue(last, out row)) { lit.Visibility = Visibility.Collapsed; return; }
            if (!row.IsArrangeValid) sideGrid.UpdateLayout();
            Point at = row.TranslatePoint(new Point(0, 0), sideGrid);
            lit.Visibility = Visibility.Visible;
            if (lit.Width != row.ActualWidth) lit.Width = row.ActualWidth;
            if (lit.Height != row.ActualHeight) lit.Height = row.ActualHeight;
            if (lit.Margin.Left != at.X) lit.Margin = new Thickness(at.X, 0, 0, 0);
            double from = litMove.Y;
            litMove.BeginAnimation(TranslateTransform.YProperty, null);
            litMove.Y = at.Y;
            if (glide && Math.Abs(from - at.Y) > 0.5)
                litMove.BeginAnimation(TranslateTransform.YProperty, new System.Windows.Media.Animation.DoubleAnimation(from, at.Y, TimeSpan.FromMilliseconds(Motion.Ms("settings_page", 320))) { EasingFunction = Motion.Bouncy(320), FillBehavior = System.Windows.Media.Animation.FillBehavior.Stop });
        }

        // The open page's label turns white over the highlight (a colour change: no layout)
        void Mark(string was, string now)
        {
            TextBlock t;
            if (sideLabels.TryGetValue(was, out t)) t.Foreground = Theme.Primary;
            if (sideLabels.TryGetValue(now, out t)) t.Foreground = Brushes.White;
            Border row;
            if (sideRows.TryGetValue(now, out row)) row.Background = Brushes.Transparent; // (clicked: the pointer's still over it, its hover grey goes)
            if (sideRows.TryGetValue(was, out row) && row.IsMouseOver) row.Background = Theme.FillHover;
        }

        static FrameworkElement GroupLabel(string text)
        {
            var t = Dropdown.Text(text, 11, Theme.Secondary, true);
            t.Margin = new Thickness(20, 10, 0, 3);
            return t;
        }

        FrameworkElement SideRow(string[] s)
        {
            bool on = s[0] == last;
            var dp = new DockPanel();
            var tile = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(5.5), Background = Tile(s[2]), Child = Dropdown.Glyph(s[1], 11, Brushes.White) };
            dp.Children.Add(tile);
            if (!narrow)
            {
                tile.Margin = new Thickness(0, 0, 9, 0);
                var label = Dropdown.Text(s[0], 13, on ? Brushes.White : Theme.Primary, false);
                label.TextTrimming = TextTrimming.CharacterEllipsis;
                sideLabels[s[0]] = label;
                dp.Children.Add(label);
            }
            var b = new Border { CornerRadius = new CornerRadius(7), Padding = narrow ? new Thickness(6) : new Thickness(6, 4, 8, 4), Margin = new Thickness(narrow ? 9 : 10, 1, narrow ? 9 : 10, 1), Child = dp, Cursor = Cursors.Hand, ToolTip = narrow ? s[0] : null };
            sideRows[s[0]] = b;
            // (the open page's row shows only the blue pill: its own hover grey sat offset behind it, a doubled shape)
            b.Background = Brushes.Transparent;
            b.MouseEnter += (o, e) => { if (s[0] != last) b.Background = Theme.FillHover; };
            b.MouseLeave += (o, e) => b.Background = Brushes.Transparent;
            b.MouseLeftButtonUp += (o, e) => Go(s[0]);
            return b;
        }

        // ---------------------------------------------------------- search

        // Every page's rows (title, caption), noted as each page was built; pages not built yet are built first (while
        // typing, not during an animation). shortcut: FRIDAY's pages aren't searched (each is its own sub-page)
        System.Collections.Generic.IEnumerable<string[]> Hits()
        {
            foreach (string[] s in Sections) if (!built.ContainsKey(s[0])) BuildPage(s[0]); // (a stale page's rows are still the same rows: searched as they are)
            string[] words = search.Text.Trim().Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
            return Sections.SelectMany(s => built[s[0]].Rows)
                           .Where(r => words.All(w => (r[1] + " " + r[2]).IndexOf(w, StringComparison.OrdinalIgnoreCase) >= 0))
                           .GroupBy(r => r[0] + "\n" + r[1]).Select(g => g.First()).Take(40).ToList();
        }

        FrameworkElement Hit(string[] r)
        {
            var text = new StackPanel();
            var t = Dropdown.Text(r[1], 12.5, Theme.Primary, false);
            t.TextTrimming = TextTrimming.CharacterEllipsis;
            text.Children.Add(t);
            text.Children.Add(Dropdown.Text(r[0], 11, Theme.Secondary, false));
            var b = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(9, 4, 8, 5), Margin = new Thickness(10, 1, 10, 1), Child = text, Cursor = Cursors.Hand };
            Theme.Hover(b, Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) => Pick(r);
            return b;
        }

        void Pick(string[] r)
        {
            glowRow = r[1] == r[0] ? null : r[1];
            search.Text = ""; // (the sidebar's pages come back)
            Go(r[0]); // (Show lights the row)
        }

        // The row a search picked: scrolled into view, a 600 ms accent glow (opacity only)
        void Glow(bool afterSlide)
        {
            if (glowRow == null) return;
            FrameworkElement row = Find(pane, glowRow);
            glowRow = null;
            if (row == null) return;
            var fill = new SolidColorBrush(((SolidColorBrush)Theme.Accent).Color) { Opacity = 0 };
            if (row is Panel) ((Panel)row).Background = fill; else if (row is TextBlock) ((TextBlock)row).Background = fill; else return;
            row.BringIntoView();
            var a = new System.Windows.Media.Animation.DoubleAnimationUsingKeyFrames { BeginTime = TimeSpan.FromMilliseconds(afterSlide ? 300 : 0) };
            a.KeyFrames.Add(new System.Windows.Media.Animation.LinearDoubleKeyFrame(0.45, System.Windows.Media.Animation.KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(150))));
            a.KeyFrames.Add(new System.Windows.Media.Animation.EasingDoubleKeyFrame(0, System.Windows.Media.Animation.KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(600)), new System.Windows.Media.Animation.QuadraticEase()));
            fill.BeginAnimation(Brush.OpacityProperty, a);
        }

        static FrameworkElement Find(DependencyObject root, string tag)
        {
            foreach (object c in LogicalTreeHelper.GetChildren(root))
            {
                var f = c as FrameworkElement;
                if (f == null) continue;
                if (tag.Equals(f.Tag as string)) return f;
                FrameworkElement r = Find(f, tag);
                if (r != null) return r;
            }
            return null;
        }

        // ---------------------------------------------------------- reset

        // "Reset this page to defaults": asks first; only the open page's settings change (the ones its rows registered)
        void ResetLink()
        {
            if (resets.Count == 0) return;
            if (confirmReset && page == last)
            {
                var mine = resets;
                Group(Row("Reset " + page + " to its defaults?", "Only the settings on this page change", Buttons(Button("Cancel", () => confirmReset = false),
                    Button("Reset", () => { confirmReset = false; foreach (Action r in mine.ToList()) { try { r(); } catch (Exception e) { Log.Write(e); } } }))));
                return;
            }
            var link = Dropdown.Text("Reset this page to defaults", 12, Theme.Accent, false);
            link.Margin = new Thickness(4, 2, 0, 0);
            link.Cursor = Cursors.Hand;
            link.HorizontalAlignment = HorizontalAlignment.Left;
            string here = page;
            link.MouseLeftButtonUp += (s, e) => { confirmReset = true; glowRow = "Reset " + here + " to its defaults?"; Build(); };
            pane.Children.Add(link);
        }

        // A setting a chip row sets: back to def on Reset (then apply runs), when it isn't already
        void Default(string key, string def, Action apply)
        {
            if (Settings.Get(key, def) != def) resets.Add(() => { Settings.Set(key, def); if (apply != null) apply(); });
        }

        // ---------------------------------------------------------- live previews

        // Appearance: a mini wallpaper with the bar and a menu in the glass's colour and strength now
        Border LookPreview()
        {
            lookPreview = Card();
            lookBar = lookMenu = null;
            DrawLook();
            return lookPreview;
        }
        SolidColorBrush lookBar, lookMenu; // the preview's two colours: a slider move only changes these (rebuilding the tree on every pixel was the slow part)

        Color LookMenuColour()
        {
            double a = GlassWindow.Solid ? 245 : 110 + 80 * GlassWindow.Tint;
            Color glass = Theme.Light ? Color.FromArgb((byte)a, 246, 246, 248) : Color.FromArgb((byte)a, 16, 16, 20);
            return GlassColours.Mix(glass, GlassColours.For(GlassColours.Mode == "permenu" ? "wifi" : null, null));
        }

        void DrawLook()
        {
            if (lookPreview == null) return;
            Color barColour = GlassColours.Mix(Theme.Bar.Color, GlassColours.For("bar", null));
            if (lookBar != null) { lookBar.Color = barColour; lookMenu.Color = LookMenuColour(); return; }
            lookBar = new SolidColorBrush(barColour); lookMenu = new SolidColorBrush(LookMenuColour());
            var g = new Grid();
            var bar = new DockPanel { Height = 16, VerticalAlignment = VerticalAlignment.Top, Background = lookBar };
            var apple = new Border { Width = 9, Height = 7, CornerRadius = new CornerRadius(2), Background = Theme.BarInk, Margin = new Thickness(10, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
            bar.Children.Add(apple);
            var clock = Dropdown.Text("9:41", 9, Theme.BarInk, true);
            clock.Margin = new Thickness(0, 0, 10, 0);
            clock.VerticalAlignment = VerticalAlignment.Center;
            DockPanel.SetDock(clock, System.Windows.Controls.Dock.Right);
            bar.Children.Add(clock);
            var menus = Dropdown.Text("Finder   File   Edit   View", 9, Theme.BarInk, false);
            menus.VerticalAlignment = VerticalAlignment.Center;
            bar.Children.Add(menus);
            g.Children.Add(bar);
            var rows = new StackPanel { Margin = new Thickness(8, 6, 8, 6) };
            rows.Children.Add(Dropdown.Text("Wi-Fi", 10.5, Theme.Primary, true));
            var lit = new Border { CornerRadius = new CornerRadius(4), Background = Theme.Accent, Padding = new Thickness(5, 1, 5, 2), Margin = new Thickness(-5, 3, -5, 1), Child = Dropdown.Text("Home", 10, Brushes.White, false) };
            rows.Children.Add(lit);
            rows.Children.Add(Dropdown.Text("Other networks…", 10, Theme.Secondary, false));
            g.Children.Add(new Border
            {
                Width = 140, CornerRadius = new CornerRadius(9), Margin = new Thickness(0, 22, 40, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top,
                Background = lookMenu, BorderBrush = Theme.FillHover2, BorderThickness = new Thickness(0.5), Child = rows,
            });
            ((Grid)lookPreview.Child).Children.Clear();
            ((Grid)lookPreview.Child).Children.Add(g);
        }

        // Dock: the dock at its size, with magnification, on its side of the screen
        Border DockPreview()
        {
            var card = Card();
            double size = Settings.Num("dock_size", 48) * 0.5;
            bool magnify = Settings.On("magnify", true);
            string where = Settings.Get("dock_position", "bottom");
            bool across = where == "bottom";
            var icons = new StackPanel { Orientation = across ? Orientation.Horizontal : Orientation.Vertical, Margin = new Thickness(4) };
            string[] colours = { "#0A84FF", "#34C759", "#FF9500", "#FF2D55", "#5E5CE6", "#30B0C7" };
            for (int i = 0; i < colours.Length; i++)
            {
                double s = magnify && i == 2 ? size * 1.45 : magnify && (i == 1 || i == 3) ? size * 1.15 : size;
                icons.Children.Add(new Border { Width = s, Height = s, CornerRadius = new CornerRadius(s * 0.24), Background = Tile(colours[i]), Margin = new Thickness(2), VerticalAlignment = VerticalAlignment.Bottom,
                    HorizontalAlignment = where == "left" ? HorizontalAlignment.Left : where == "right" ? HorizontalAlignment.Right : HorizontalAlignment.Center });
            }
            double a = GlassWindow.Solid ? 245 : 110 + 80 * GlassWindow.Tint;
            Color glass = Theme.Light ? Color.FromArgb((byte)a, 246, 246, 248) : Color.FromArgb((byte)a, 16, 16, 20);
            var pill = new Border { CornerRadius = new CornerRadius(size * 0.36 + 4), Background = new SolidColorBrush(GlassColours.Mix(glass, GlassColours.For("dock", null))), BorderBrush = Theme.FillHover2, BorderThickness = new Thickness(0.5), Child = icons, Margin = new Thickness(8),
                HorizontalAlignment = where == "left" ? HorizontalAlignment.Left : where == "right" ? HorizontalAlignment.Right : HorizontalAlignment.Center,
                VerticalAlignment = across ? VerticalAlignment.Bottom : VerticalAlignment.Center };
            ((Grid)card.Child).Children.Add(pill);
            return card;
        }

        // A preview card: a made-up wallpaper, rounded like the groups
        static Border Card()
        {
            var wall = new LinearGradientBrush(Color.FromRgb(46, 88, 158), Color.FromRgb(168, 82, 128), 25);
            wall.Freeze();
            return new Border { Height = 120, CornerRadius = new CornerRadius(12), Background = wall, Margin = new Thickness(0, 0, 0, 14), ClipToBounds = true, Child = new Grid(), BorderBrush = Theme.FillHover2, BorderThickness = new Thickness(0.5) };
        }

        // ---------------------------------------------------------- the pages

        // Which Settings > Animations sections show at the bottom of a page
        static string[] AnimSections(string page)
        {
            switch (page)
            {
                case "Appearance": return new[] { "General" };
                case "Menu Bar": return new[] { "Menu Bar" };
                case "Dock": return new[] { "Dock" };
                case "Desktop and Widgets": return new[] { "Desktop", "Widgets" };
                case "Notifications": return new[] { "Notifications" };
                default: return new string[0];
            }
        }

        void Fill()
        {
            switch (page)
            {
                case "General":
                    Group(Row("Keyboard light", "G-Helper puts its own level back on plug / unplug and wake", Chips(new[] { "Off", "Low", "Med", "High" }, KeyboardLight.Level, KeyboardLight.Set, 230)));
                    Group(Row("Volume click", "A soft click when the volume changes", Opt("volume_click", false)),
                        Row("Spotlight web results", "\"Search the web\" at the end of Spotlight's results", Opt("spotlight_web", true)));
                    break;

                case "Appearance":
                    pane.Children.Add(LookPreview());
                    string[] looks = { "dark", "light", "auto" };
                    Default("appearance", "dark", () => Appearance.Set("dark"));
                    if (Math.Abs(GlassWindow.Tint - 0.5) > 0.001) resets.Add(() => GlassWindow.SetTint(0.5));
                    if (GlassColours.Mode != "default") resets.Add(() => GlassColours.Set("default"));
                    if (Settings.On("iphone", false)) resets.Add(() => App.Apply("iphone", false));
                    Group(Row("Appearance", "Auto: light from sunrise to sunset at your weather city", Chips(new[] { "Dark", "Light", "Auto" }, Array.IndexOf(looks, Appearance.Mode), i => Appearance.Set(looks[i]), 210)),
                        Row("Glass", "Clear to tinted, for every glass surface", TintSlider()),
                        Row("Glass colour", ColourCaption(), ColourChips()),
                        Row("Reduce transparency", "Solid panels instead of see-through glass; lighter on the GPU", Opt("solid_glass", false)),
                        Row("Glass highlights", "A soft light follows the mouse over glass", Toggle("highlights")),
                        Row("iPhone style", "Smoother corners, buttons that press in, volume and alerts in the island, coloured cards, banners out of the island", Switch(Settings.On("iphone", false), on => App.Apply("iphone", on))));
                    // icon colours (IconColors.cs): one switch for all, then one per place (hidden while all are off)
                    Header("Icon Colours", "Off: every icon in the one ink colour, as macOS");
                    if (!IconColors.Any) resets.Add(() => IconColors.Set("icon_color", true));
                    foreach (var c in IconColors.All) { string k = "icon_color_" + c.Id; if (!Settings.On(k, true)) resets.Add(() => IconColors.Set(k, true)); }
                    Group(Row("Colourful icons", null, Switch(IconColors.Any, on => { IconColors.Set("icon_color", on); })));
                    if (IconColors.Any) Group(IconColors.All.Select(c => Row(c.Name, c.Caption, Switch(Settings.On("icon_color_" + c.Id, true), on => IconColors.Set("icon_color_" + c.Id, on)))).ToArray());
                    break;

                case "Animations":
                    Group(Row("Animations", "Off: everything shows and hides at once", Opt("anim", true)),
                        Row("Reduce motion", "No bounces or springs: things slide and fade", Opt("reduce_motion", false)));
                    Default("anim_live_fps", "30", Motion.Restart);
                    Group(Row("Follow Windows' animation effects", "Off in Windows (Accessibility > Visual effects): off here too", Opt("anim_follow_windows", true)),
                        Row("On battery: use the simple animations", "The picked looks wait for the charger: menus, banners, the Island and the rest play as before, live ones stop", Opt("anim_battery_simple", true)),
                        Row("Pause animations while gaming", "Nothing animates while a game or a fullscreen app is in front (live ones always pause then)", Opt("anim_game_pause", true)),
                        Row("Live animations", "Charging pulse, Wi-Fi search, FRIDAY ring, music bars. 30 fps is smoother; 15 fps costs about half the CPU",
                            Chips(new[] { "15 fps", "30 fps" }, Motion.LiveFps >= 30 ? 1 : 0, i => { Settings.Set("anim_live_fps", i == 1 ? 30 : 15); Motion.Restart(); }, 150)));
                    // (the chips show the rate running now, not the saved one: a Reset saves 120 without restarting)
                    Group(Row("Animation frame rate", "120 fps matches the screen; 60 fps costs less CPU for menus, banners and slides (Mission Control, the genie and the Island always follow the screen). Glass restarts to switch",
                        Chips(new[] { "60 fps", "120 fps" }, App.AnimFps == 60 ? 0 : 1, i => { int want = i == 0 ? 60 : 120; Settings.Set("anim_fps", want.ToString()); if (want != App.AnimFps) App.Restart(); }, 150)));
                    Default("anim_fps", "120", null);
                    foreach (string section in Motion.All.Select(a => a.Section).Distinct()) AnimRows(section, section == "General" ? "Glass Look" : section);
                    break;

                case "Menu Bar":
                    // Round 6 (owner approved): every option of the dynamic menu bar, applied at once (no restart), with a
                    // drawing of the bar as the choices stand
                    if (!Spectrum.Allowed) resets.Add(() => { Settings.Set("music_bars_sound", "1"); Spectrum.Check(); });
                    Action mbRedraw;
                    var mbPreview = MenuBar.Preview(out mbRedraw);
                    Action mbApply = () => { if (MenuBar.Current != null) MenuBar.Current.Options(); mbRedraw(); };
                    Func<string, string, string[], string[], double, FrameworkElement> mbPick = (key, current, names, values, w) =>
                        Chips(names, Math.Max(0, Array.IndexOf(values, current)), i => { Settings.Set(key, values[i]); mbApply(); }, w);
                    Func<string, bool, FrameworkElement> mbSwitch = (key, def) => Switch(Settings.On(key, def), v => { Settings.Set(key, v ? "1" : "0"); mbApply(); });
                    DateTime mbNow = DateTime.Now;
                    string mbTime = mbNow.ToString(System.Globalization.CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern, System.Globalization.CultureInfo.CurrentCulture);
                    int mbStatus = !Settings.On("bar_sound", true) ? 0 : Settings.On("bar_focus", true) && Settings.On("privacy_dots", true) ? 2 : 1;
                    Group(mbPreview);
                    Group(Row("Refresh menu bar", "Recheck display size and icon scale",
                        Button("Refresh", () => { if (MenuBar.Current != null) MenuBar.Current.RefreshMenuBar(); })),
                        Row("Microphone and camera activity", null, Button("Open", () => Privacy.Open(null))));
                    Group(Row("Menu bar", null, Toggle("menubar")),
                        Row("Style", "Automatic: islands on the desktop, a full bar when an app is maximised. Minimal: a clock until the mouse touches the top edge",
                            mbPick("bar_style", MenuBar.Style, new[] { "Islands", "Automatic", "Full bar", "Minimal" }, new[] { "islands", "auto", "full", "minimal" }, 330)),
                        Row("Look", "Mock: the charcoal pills. Album: the song's pill takes its cover's colour", mbPick("bar_island_look", Settings.Get("bar_island_look", "mock"),
                            new[] { "Mock", "Light", "Outlined", "Bubbles", "Album", "None" }, new[] { "mock", "light", "outlined", "bubbles", "album", "bare" }, 420)),
                        Row("Light look follows light / dark mode", "The mock's charcoal pills in dark mode", mbSwitch("bar_light_follow", false)),
                        Row("When an app is maximised", "With the Islands style", mbPick("bar_maximised", Settings.Get("bar_maximised", "stay"), new[] { "Stay islands", "Melt into a bar" }, new[] { "stay", "melt" }, 260)),
                        Row("Middle island when nothing plays", "Music, timers, calls and downloads take it while they're on",
                            mbPick("bar_idle", Settings.Get("bar_idle", "hide"), new[] { "Hide", "Date", "Weather" }, new[] { "hide", "date", "weather" }, 230)),
                        Row("Window spacing", "How far below the screen's top maximised windows start. Float over: the right pill can cover a maximised window's Close button", mbPick("bar_spacing", Settings.Get("bar_spacing", "flush"), new[] { "Flush", "Small gap", "Tight", "Float over" }, new[] { "flush", "gap", "tight", "float" }, 360)),
                        Row("Size", null, mbPick("bar_size", Settings.Get("bar_size", "regular"), new[] { "Regular", "Compact" }, new[] { "regular", "compact" }, 200)),
                        Row("Colour", null, mbPick("bar_colour", Settings.Get("bar_colour", "dark"), new[] { "Dark glass", "Glass colour", "Wallpaper" }, new[] { "dark", "glass", "wallpaper" }, 300)),
                        Row("Full-screen video and games", "Games always hide it; over video the mouse at the top edge brings the bar back",
                            mbPick("bar_fullscreen", Settings.Get("bar_fullscreen", "pill"), new[] { "Clock pill", "Hide" }, new[] { "pill", "hide" }, 200)),
                        Row("Music bars move with the sound", "Off: Glass stops listening to the sound and the bars stay still", Switch(Spectrum.Allowed, on => { Settings.Set("music_bars_sound", on ? "1" : "0"); Spectrum.Check(); })),
                        Row("Hide the menu bar automatically", "It slides away and comes back when the mouse touches the top edge", Opt("bar_autohide", false)),
                        Row("App menus", "File, Edit, View... of the app in front, listed when you click its name", Opt("app_menus", true)));
                    Header("Key Feedback", "Automatic keeps activities visible and uses a floating popup for repeated adjustments.");
                    Func<int, FrameworkElement> hudPlacement = kind => Chips(Hud.PlacementLabels, Hud.Placement(kind), i => Hud.SetPlacement(kind, i), 310);
                    Group(Row("Volume", null, hudPlacement(0)),
                        Row("Brightness", null, hudPlacement(1)),
                        Row("Keyboard light", null, hudPlacement(2)),
                        Row("Microphone", null, hudPlacement(3)));
                    Header("Clock and Status", null);
                    // Date and time, part by part (the defaults: the mock's "Sat 12 Dec 9:41"; an old Clock preset gives its own)
                    string mbCs = Settings.Get("bar_clock", Settings.On("clock_date", true) ? "full" : "time");
                    Group(Row("Weekday", null, mbPick("bar_weekday", Settings.Get("bar_weekday", mbCs == "time" ? "off" : "short"), new[] { mbNow.ToString("ddd"), mbNow.ToString("dddd"), "Off" }, new[] { "short", "long", "off" }, 300)),
                        Row("Day of the month", null, mbSwitch("bar_day", mbCs == "full")),
                        Row("Month", null, mbPick("bar_month", Settings.Get("bar_month", mbCs == "full" ? "short" : "off"), new[] { mbNow.ToString("MMM"), mbNow.ToString("MMMM"), "Off" }, new[] { "short", "long", "off" }, 300)),
                        Row("Year", null, mbSwitch("bar_year", false)),
                        Row("24-hour clock", null, mbSwitch("bar_24h", System.Globalization.CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.StartsWith("H"))),
                        Row("Show seconds", null, mbSwitch("clock_seconds", false)),
                        Row("Date", null, mbPick("bar_date_first", Settings.On("bar_date_first", true) ? "1" : "0", new[] { "Before the time", "After the time" }, new[] { "1", "0" }, 280)),
                        Row("Show AM/PM", "With the 12-hour clock", mbSwitch("bar_ampm", false)),
                        Row("Battery", "Segments: the mock's (five bars in a rounded outline, all in the level's colour)", mbPick("bar_battery_style", Settings.Get("bar_battery_style", "segments"), new[] { "Segments", "Outline", "Solid", "Slim" }, new[] { "segments", "outline", "solid", "slim" }, 340)),
                        Row("Charging animation", "A small bolt shows beside the battery while it's plugged in", mbPick("bar_charge_anim", Settings.Get("bar_charge_anim", "pulse"), new[] { "Pulse", "Shimmer", "None" }, new[] { "pulse", "shimmer", "none" }, 280)),
                        Row("Battery percentage", "Inside: with the Outline battery", mbPick("bar_battery_text", MenuBar.BatteryText,
                            new[] { "Shown", "Off", "When low" }, new[] { "both", "icon", "low" }, 280)),
                        Row("Percentage place", null, mbPick("bar_battery_pct_at", Settings.Get("bar_battery_pct_at", "beside"), new[] { "Beside", "Inside" }, new[] { "beside", "inside" }, 220)),
                        Row("Low battery colours", "Green, then orange at 40% and red at 20% (with Icon Colours on in General)", mbSwitch("bar_battery_low", true)),
                        Row("Status icons", "Wi-Fi, Bluetooth and battery; then volume; then Focus and the mic dot (each can be switched below)",
                            Chips(new[] { "Basic", "+ Volume", "+ Focus, mic" }, mbStatus, i => { Settings.Set("bar_sound", i >= 1 ? "1" : "0"); Settings.Set("bar_focus", i == 2 ? "1" : "0"); App.Apply("privacy_dots", i == 2); mbApply(); }, 300)),
                        Row("Left island", null, mbPick("bar_left", Settings.Get("bar_left", "menus"), new[] { "Name and menus", "Name only" }, new[] { "menus", "name" }, 300)),
                        Row("Weather", Settings.Get("weather_city", "").Length > 0 ? "Temperature next to the date" : "Set a weather city first (Desktop and Widgets)", Opt("bar_weather", false)));
                    Header("Icon Styles", "The first of each is the mock's; colours follow Settings > General \"Icon Colours\"");
                    Group(Row("Wi-Fi", null, mbPick("bar_icon_wifi", BarIcons.Style("wifi", "fan"), new[] { "Fan", "Bars" }, new[] { "fan", "bars" }, 200)),
                        Row("Bluetooth", null, mbPick("bar_icon_bt", BarIcons.Style("bt", "line"), new[] { "Line", "Badge" }, new[] { "line", "badge" }, 200)),
                        Row("Sound", null, mbPick("bar_icon_sound", BarIcons.Style("sound", "waves"), new[] { "Waves", "Bars" }, new[] { "waves", "bars" }, 200)),
                        Row("Control Center", null, mbPick("bar_icon_cc", BarIcons.Style("cc", "switches"), new[] { "Switches", "Grid" }, new[] { "switches", "grid" }, 200)),
                        Row("Focus", null, mbPick("bar_icon_focus", BarIcons.Style("focus", "line"), new[] { "Line", "Solid" }, new[] { "line", "solid" }, 200)),
                        Row("Song pill icon", "In the middle pill while a song plays", mbPick("island_song_icon", Settings.Get("island_song_icon", "cover") == "art" ? "cover" : Settings.Get("island_song_icon", "cover"), new[] { "Cover + equaliser", "Equaliser only", "Green note" }, new[] { "cover", "eq", "note" }, 400)),
                        Row("Song pill colour", null, mbPick("island_song_colour", Settings.Get("island_song_colour", "album"), new[] { "Album tint", "Charcoal" }, new[] { "album", "charcoal" }, 240)),
                        Row("Song pill details", "Full: the round cover, the artist and a progress line", mbPick("island_song_details", Settings.Get("island_song_details", "simple"), new[] { "Simple", "Full" }, new[] { "simple", "full" }, 200)),
                        Row("App icon", "Beside the app's name", mbPick("bar_app_icon", Settings.Get("bar_app_icon", "mono"), new[] { "One colour", "Full colour" }, new[] { "mono", "colour" }, 240)),
                        Row("Tray icons", "Other apps' icons, in a small pill left of the status icons", mbPick("bar_tray", Settings.Get("bar_tray", "hover"), new[] { "On hover", "Always", "Off" }, new[] { "hover", "always", "off" }, 280)));
                    Header("Shown in the Bar", null);
                    Group(Row("Glass logo", "The logo menu (sleep, restart, shut down) at the far left", Switch(Settings.On("bar_logo", false), v => { Settings.Set("bar_logo", v ? "1" : "0"); mbApply(); })),
                        Row("Spotlight search", null, Opt("bar_search", false)),
                        Row("Mic and camera dots", "Orange / green while an app uses the mic or camera", Opt("privacy_dots", true)),
                        Row("Sound", "Scroll over it to change the volume", Opt("bar_sound", true)),
                        Row("Battery", null, Opt("bar_battery", true)),
                        Row("Bluetooth", null, Opt("bar_bt", true)),
                        Row("Wi-Fi", null, Opt("bar_wifi", true)),
                        Row("Focus", "A moon while a Focus is on", Switch(Settings.On("bar_focus", true), v => { Settings.Set("bar_focus", v ? "1" : "0"); mbApply(); })),
                        Row("Status icons", "One button: sound, Wi-Fi, Bluetooth and the battery open Control Center together. Separate: each opens its own menu, and a Control Center button is added", mbPick("bar_status", MenuBar.StatusMode, new[] { "One button", "Separate + CC button" }, new[] { "one", "separate" }, 320)),
                        Row(Friday.Name, "Your assistant (not set up yet)", Opt("bar_friday", false)));
                    Header("Menu Bar Icons", "Switched on: always shown in the bar; off: in the ›› grid (or drag icons between the two)");
                    var icons = TrayService.Shown.Where(t => !string.IsNullOrEmpty(t.Exe)).GroupBy(t => t.Exe, StringComparer.OrdinalIgnoreCase).OrderBy(g => System.IO.Path.GetFileNameWithoutExtension(g.Key))
                        .Select(g => { string exe = g.Key; bool on = MenuBar.TrayKept(exe); return Row(AppName(exe), null, Switch(on, v => MenuBar.PinTray(exe, v))); }).ToArray();
                    if (icons.Length > 0) Group(icons); else Note("No apps have menu bar icons right now.");
                    break;

                case "Dock":
                    pane.Children.Add(DockPreview());
                    Header("Show in Dock", null);
                    Group(Dock.FixedItems.Select(k =>
                    {
                        string key = Dock.FixedKey(k);
                        Default(key, "1", () => { if (App.Dock != null) App.Dock.Refresh(); });
                        string name = Dock.FixedLabel(k);
                        var toggle = Switch(Settings.On(key, true), on =>
                        {
                            Settings.Set(key, on ? "1" : "0");
                            if (App.Dock != null) App.Dock.Refresh();
                        });
                        System.Windows.Automation.AutomationProperties.SetName(toggle, name);
                        return Row(name, null, toggle);
                    }).ToArray());
                    Group(Row("Dock", null, Toggle("dock")),
                        Row("Magnification", "Icons grow under the mouse", Toggle("magnify")),
                        Row("Minimize windows into the dock", null, Toggle("minimize_fx")),
                        Row("Hide Windows taskbar", "Only while the dock and the menu bar are both on", Toggle("hide_taskbar")));
                    double[] sizes = { 40, 48, 58, 68 };
                    string[] sides = { "bottom", "left", "right" };
                    Action reload = () => { if (App.Dock != null) App.Dock.Reload(); };
                    Default("dock_size", "48", reload);
                    Default("dock_position", "bottom", reload);
                    Group(Row("Size", null, Chips(new[] { "Small", "Medium", "Large", "Huge" }, Array.IndexOf(sizes, Settings.Num("dock_size", 48)), i => { Settings.Set("dock_size", sizes[i]); reload(); }, 260)),
                        Row("Position on screen", null, Chips(new[] { "Bottom", "Left", "Right" }, Array.IndexOf(sides, Settings.Get("dock_position", "bottom")), i => { Settings.Set("dock_position", sides[i]); reload(); }, 230)));
                    break;

                case "Desktop and Widgets":
                    string city = Settings.Get("weather_city", "");
                    Group(Row("Desktop widgets", null, Toggle("widgets")),
                        Row("Widgets on the desktop", "Add, remove and resize them", Button("Edit Widgets…", WidgetGallery.Open)),
                        Row("Dim widgets", "Widgets fade while an app is in front", Opt("dim_widgets", false)));
                    Group(Row("Weather city", city.Length > 0 ? city + " (also sets sunrise / sunset for Auto appearance)" : "Not set", Button("Change…", Weather.AskCity)));
                    Group(Row("Click wallpaper to show the desktop", "Windows move aside, like macOS", Opt("wallpaper_click", true)),
                        Row("Glass desktop menu", "Right-click empty desktop for Glass's menu (Shift+right-click: Windows' menu)", Opt("desktop_menu", true)),
                        Row("Screenshot thumbnail", "A small preview bottom right after a screenshot", Opt("screenshot_thumb", true)),
                        Row("Screen time", "Counts time per app for the Screen Time widget", Opt("screen_time", true)));
                    break;

                case "Hot Corners":
                    var corners = new[] { new[] { "tl", "Top left" }, new[] { "tr", "Top right" }, new[] { "bl", "Bottom left" }, new[] { "br", "Bottom right" } };
                    foreach (string[] c in corners) Default("corner_" + c[0], c[0] == "tr" ? "desktop" : "off", null);
                    Group(corners.Select(c => Wide(c[1], null, Chips(ShowDesktop.ActNames, Array.IndexOf(ShowDesktop.Acts, ShowDesktop.Action(c[0])), i => Settings.Set("corner_" + c[0], ShowDesktop.Acts[i]), double.NaN))).ToArray());
                    break;

                case "Notifications":
                    Group(Row("Do Not Disturb", "No banners; notifications wait in Notification Center", Switch(Notify.Dnd, on => Glass.Focus.Mode = on ? "dnd" : "")), // (through Focus, as Notification Center does: a Focus timer is cleared)
                        Row("Preview", "Shows a sample banner", Button("Show", Notify.Sample)));
                    double[] secs = { 4, 6, 10 };
                    string[] previews = { "always", "never" };
                    Default("banner_secs", "6", null);
                    Default("notify_preview", "always", null);
                    Group(Row("Banners stay for", null, Chips(new[] { "4 s", "6 s", "10 s" }, Array.IndexOf(secs, Settings.Num("banner_secs", 6)), i => Settings.Set("banner_secs", secs[i]), 200)),
                        Row("Show message text", "Off: only the app's name, the message waits in Notification Center", Chips(new[] { "Show", "Hide" }, Array.IndexOf(previews, Settings.Get("notify_preview", "always")), i => Settings.Set("notify_preview", previews[i]), 160)));
                    Group(Row("Which apps can notify you", "Set per app in Windows", Button("Windows Settings…", () => Catalog.Open("ms-settings:notifications"))));
                    break;

                case "Focus":
                    string[] modes = { "", "dnd", "work", "gaming", "sleep" };
                    string mode = Glass.Focus.Mode;
                    DateTime? until = Glass.Focus.Until;
                    Group(Wide("Focus", mode != "" && until != null ? "On until " + until.Value.ToString("t", System.Globalization.CultureInfo.CurrentCulture) : "Work, Gaming and Sleep let through banners from the apps you pick",
                        Chips(modes.Select(Glass.Focus.Name).ToArray(), Array.IndexOf(modes, mode), i => Glass.Focus.Mode = modes[i], double.NaN)));
                    Group(Row("Allowed apps and timers", "In the Focus menu", Button("Open Focus…", Glass.Focus.Open)));
                    Note("Blocked notifications wait in Notification Center.");
                    break;

                case "Live Activities":
                    // v6 (owner, 2026-12-13): every activity but the song on a near-black island, ringed, glowing and tinted in its colour
                    Header("Look", "Every activity but music: a 1.5 px ring in its colour, a glow round the island and a tint in it. The glow breathes only when something needs you");
                    {
                        string[] styles = { "glow_tint", "glow", "tint", "plain" };
                        int on = Math.Max(0, Array.IndexOf(styles, Settings.Get("live_style", "glow_tint")));
                        Action redo = () => { if (NowBar.Current != null) NowBar.Current.Update(); };
                        var glow = new PillSlider("") { Width = 210 };
                        glow.Set(Math.Max(0, Math.Min(28, Settings.Num("live_glow", 14))) / 28, false);
                        glow.Changed = v => NowBar.Preview("live_glow", Math.Round(v * 28)); // (saved once it rests)
                        var tint = new PillSlider("") { Width = 210 };
                        tint.Set(Math.Max(0, Math.Min(45, Settings.Num("live_tint", 20))) / 45, false);
                        tint.Changed = v => NowBar.Preview("live_tint", Math.Round(v * 45));
                        Group(Row("Activity style", null, Chips(new[] { "Glow + tint", "Glow only", "Tint only", "Plain dark" }, on, k => { Settings.Set("live_style", styles[k]); redo(); Build(); }, 380)),
                              Row("Glow", "How far the glow reaches (0 to 28 px)", glow),
                              Row("Tint", "How much of the colour is in the island (0 to 45%)", tint));
                    }
                    Header("Priority", "Which one keeps the big island when several are on; the next is the bubble beside it (\u201C+N\u201D for the rest). Scroll over the island to cycle");
                    {
                        System.Collections.Generic.List<string> pr = NowBar.Priority();
                        Group(pr.Select((key, n) =>
                        {
                            var parts = new System.Collections.Generic.List<FrameworkElement>();
                            if (n > 0) parts.Add(Button("\u2191", () => { NowBar.MovePriority(key, -1); Build(); }));
                            if (n < pr.Count - 1) parts.Add(Button("\u2193", () => { NowBar.MovePriority(key, 1); Build(); }));
                            return Row((n + 1) + ".  " + NowBar.PriorityName(key), null, Buttons(parts.ToArray()));
                        }).ToArray());
                    }
                    Header("Activities", "Each one on or off");
                    Group(new[] { new[] { "music", "Music" }, new[] { "call", "Calls" }, new[] { "recording", "Screen recording (ShareX)" }, new[] { "friday", "FRIDAY listening, thinking, speaking" }, new[] { "privacy", "Mic and camera dot" }, new[] { "timer", "Timers" }, new[] { "stopwatch", "Stopwatch" },
                                  new[] { "download", "Downloads" }, new[] { "copy", "File copies" }, new[] { "charging", "Charging" }, new[] { "battery", "Low battery" }, new[] { "calendar", "Next meeting" },
                                  new[] { "bluetooth", "Bluetooth device connected" }, new[] { "earbuds", "Earbuds battery" }, new[] { "focus", "Focus on and off" }, new[] { "game", "Game mode" }, new[] { "copied", "Copied to clipboard" },
                                  new[] { "rain", "Rain coming" }, new[] { "scores", "Live scores" }, new[] { "vpn", "VPN" }, new[] { "hotspot", "Hotspot" } }
                        .Select(k => Row(k[1], null, Opt("live_" + k[0], NowBar.LiveOn(k[0])))).Concat(new[] { Row("Lyrics", "Synced lyrics in the music card", Opt("lyrics", true)) }).ToArray());
                    Header("Lyrics sources", "Asked top to bottom until one has synced lyrics (your folder always first). Each gets only the song's title, artist and length (your script also the album). Test: the song playing, through just that one");
                    System.Collections.Generic.List<string> lyricOrder = LyricSources.OrderAll();
                    Group(lyricOrder.Select((id, n) => LyricRow(id, n, lyricOrder.Count)).ToArray());
                    string lyricsDir = LyricSources.Folder(), lyricsUrl = LyricSources.CustomUrl(), lyricsScript = LyricScript.Path();
                    Header("Your own lyrics", "Your folder comes before every source; \"Add lyrics\u2026\" in the music card saves there");
                    Group(Row("Lyrics folder", lyricsDir + "  (\"Artist - Title\" .lrc or .txt files)", Buttons(LyricTest("folder"),
                              Button("Open", () => { Directory.CreateDirectory(lyricsDir); Catalog.Open(lyricsDir); }),
                              Button("Browse\u2026", () =>
                              {
                                  using (var pick = new System.Windows.Forms.FolderBrowserDialog { Description = "Folder with your .lrc and .txt lyrics", SelectedPath = lyricsDir })
                                      if (pick.ShowDialog() == System.Windows.Forms.DialogResult.OK) { Settings.Set("lyrics_folder", pick.SelectedPath); Lyrics.Again(); Build(); }
                              }))),
                          Row("Your script", lyricsScript.Length == 0 ? "Not set: an .exe, .ps1, .py, .bat or .cmd" : lyricsScript,
                              Buttons(new[] { Button("Browse\u2026", () =>
                                  {
                                      var pick = new Microsoft.Win32.OpenFileDialog { Title = "Your lyrics script", Filter = "Scripts and programs (*.exe;*.ps1;*.py;*.bat;*.cmd)|*.exe;*.ps1;*.py;*.bat;*.cmd" };
                                      if (pick.ShowDialog(this) == true) { Settings.Set("lyrics_script", pick.FileName); Settings.Set("lyrics_off_script", "0"); Lyrics.Forget(); Build(); }
                                  }) }.Concat(lyricsScript.Length == 0 ? new FrameworkElement[0] : new FrameworkElement[] { Button("Remove", () => { Settings.Set("lyrics_script", ""); Lyrics.Forget(); Build(); }) }).ToArray())),
                          Row("Your lyrics server", lyricsUrlRefused ?? (lyricsUrl.Length == 0 ? "Not set. Any web address (a self-hosted Lyrica\u2026) answering LRC, text or LRCLIB-style JSON" : lyricsUrl),
                              Buttons(new[] { Button(lyricsUrl.Length == 0 ? "Set\u2026" : "Change\u2026", () => new TextPrompt("Your lyrics server",
                                      "e.g. http://localhost:8080/lyrics?artist={artist}&title={title}&duration={duration}. Only these are sent; add {key} for a key (Key\u2026). Enter saves.",
                                      u => { u = u.Trim(); lyricsUrlRefused = LyricSources.UrlProblem(u); if (lyricsUrlRefused != null) lyricsUrlRefused = "Not saved: " + lyricsUrlRefused; else { Settings.Set("lyrics_custom_url", u); Settings.Set("lyrics_off_custom", "0"); Lyrics.Forget(); } Build(); }).Show()),
                                  Button("Key\u2026", () => new TextPrompt("Key for your lyrics server", "Kept in Windows Credential Manager (Glass/lyrics-key), never in Glass's settings. Put {key} where it goes in the address. Enter saves; - removes it.",
                                      k => { Creds.Set("lyrics-key", k.Trim() == "-" ? "" : k.Trim()); Lyrics.Forget(); }).Show()) }
                                  .Concat(lyricsUrl.Length == 0 ? new FrameworkElement[0] : new FrameworkElement[] { Button("Remove", () => { Settings.Set("lyrics_custom_url", ""); lyricsUrlRefused = null; Lyrics.Forget(); Build(); }) }).ToArray())));
                    Note("Your script runs as you (not as admin, so not with UAC off), at most 8 s, and gets GLASS_ARTIST, GLASS_TITLE, GLASS_DURATION (seconds) and GLASS_ALBUM; an .exe or .py also gets them as arguments in that order. It prints LRC, plain text or LRCLIB-style JSON in UTF-8 and exits 0 when found (anything else = none). A .bat or .cmd: start with setlocal EnableDelayedExpansion and use !GLASS_TITLE! (a web page can set the title; Glass also takes \" & | < > ^ % ! out of it there) and Glass runs chcp 65001 first. A .ps1: set [Console]::OutputEncoding = [Text.Encoding]::UTF8.");
                    break;

                case "Calendar":
                    var urls = Calendar.Urls;
                    Group(Row("Google Calendar", urls.Count == 0 ? "Not connected. Your next meeting shows in the Now Bar and the calendar widget." : urls.Count + " connected (read only)",
                        Button(urls.Count == 0 ? "Connect…" : "Add…", Calendar.Ask)));
                    if (urls.Count > 0) Group(urls.Select((u, i) => Row("Calendar " + (i + 1), Host(u), Button("Remove", () => Calendar.SetUrls(Calendar.Urls.Where(x => x != u))))).ToArray());
                    Header("Add Events", "Click a day in the menu bar calendar to add an event; it goes into your Google Calendar (and your phone)");
                    Group(Row("Google sign-in", GoogleCalendar.Ready ? "Connected" : gcalStatus ?? "Needs a free Google \"Desktop app\" key once (Google Cloud Console)",
                        GoogleCalendar.Ready ? Button("Disconnect", () => { GoogleCalendar.Disconnect(); gcalStatus = null; Build(); }) : GoogleCalendar.HasKey ? Buttons(Button("New key…", () => { Settings.Set("gcal_client_id", ""); ConnectGoogle(); }), Button("Connect…", ConnectGoogle)) : Button("Connect…", ConnectGoogle)));
                    break;

                case "Battery and Power":
                    if (Appearance.OnBattery) resets.Add(() => Appearance.SetOnBattery(false));
                    Group(Row("Auto appearance only when plugged in", "On battery Auto stays dark: light lights far more of the OLED", Switch(!Appearance.OnBattery, on => Appearance.SetOnBattery(!on))));
                    Group(Wide("Keep awake", "No sleep and the screen stays on", Chips(new[] { "Off", "1 hour", "While plugged in", "Always" }, Toggles.Awake, Toggles.SetAwake, double.NaN)));
                    Header("Graphics Memory", "Glass draws on the AMD (integrated) GPU; games use the NVIDIA one");
                    Group(Row("Free graphics memory when a game starts", "Only if the Apps grid or Mission Control was opened (they keep ~120 MB until Glass restarts): Glass restarts quietly as the game starts, once per game; nothing shows over it", Opt("gfx_free_game", true)),
                        Row("Free graphics memory now", GpuMemory.Summary(), Button("Free", GpuMemory.FreeNow)));
                    break;

                case "Keyboard Shortcuts":
                    Group(Row("Spotlight", "Alt+Space", Opt("key_spotlight", true)),
                        Row("Apps", "Alt+F1 (also NVIDIA's screenshot key)", Opt("key_apps", true)),
                        Row("Mission Control", "Ctrl+Up", Opt("key_mission", true)));
                    break;

                case "About":
                    string self = Process.GetCurrentProcess().MainModule.FileName, log = System.IO.Path.Combine(Settings.Dir, "glass-errors.log");
                    Group(Row("Glass", "A macOS-style desktop for Windows", null),
                        Row("Build", File.GetLastWriteTime(self).ToString("f", System.Globalization.CultureInfo.CurrentCulture), null),
                        Row("Location", Settings.Dir, null),
                        Row("Error log", File.Exists(log) ? (new FileInfo(log).Length / 1024 + 1) + " KB" : "Nothing logged", File.Exists(log) ? Button("Open", () => Catalog.Open(log)) : null));
                    if (File.Exists(log)) Group(Row("Clear the error log", null, Button("Clear", () => { try { File.WriteAllText(log, ""); } catch (Exception ex) { Log.Write(ex); } })));
                    Group(Row("Settings folder", "Glass's settings and logs", Button("Open", () => Catalog.Open(Settings.Dir))));
                    Group(Row("What's New after updates", "A short card with the highlights the first time a new build starts", Opt("whats_new", true)),
                        Row("What's new in " + WhatsNew.Build, null, Button("Show", WhatsNew.ShowNew)),
                        Row("First-run setup", "Glass colour, Dock side, menu bar style, power plans", Button("Show", WhatsNew.ShowSetup)));
                    if (Updater.Waiting) Group(Row("A new version is waiting", "It goes in by itself while you're away; now restarts Glass", Button("Install now", Updater.InstallNow)));
                    Group(Row("Start Glass when you sign in", null, Switch(Settings.On("autostart", true), AutoStart)),
                        Row("Restart Glass", "Open apps stay open; Glass is back in a few seconds", Button("Restart", App.Restart)),
                        Row("Quit Glass", "Windows' own taskbar and banners come back", Button("Quit", App.Quit)));
                    break;

                default: FillMore(page); break;
            }
            string[] anims = AnimSections(page);
            foreach (string m in anims) AnimRows(m, anims.Length > 1 ? m + " Animations" : "Animations");
        }

        static string AppName(string exe)
        {
            string name = null;
            try { name = FileVersionInfo.GetVersionInfo(exe).FileDescription; } catch { }
            return string.IsNullOrWhiteSpace(name) ? System.IO.Path.GetFileNameWithoutExtension(exe) : name;
        }

        // The calendar links are secret: only their site is shown
        static string Host(string url) { try { return new Uri(url).Host; } catch { return "link"; } }

        // ---------------------------------------------------------- pieces

        static Brush Tile(string hex) { var b = new SolidColorBrush((Color)ColorConverter.ConvertFromString(hex)); b.Freeze(); return b; }

        // Runs a change, then redraws the pane so it shows the new state (like a menu's Rebuild)
        void Do(Action a) { calmAt = DateTime.UtcNow.AddMilliseconds(400); try { a(); } catch (Exception e) { Log.Write(e); } Build(); } // (the open page now; nothing built in the background while the change glides)

        // Runs it now; the page redraws once a press has played (a redraw replaces the button)
        void Do(Action a, int waitMs)
        {
            if (waitMs <= 0) { Do(a); return; }
            try { a(); } catch (Exception e) { Log.Write(e); }
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(waitMs) };
            t.Tick += (s, e) => { t.Stop(); if (IsLoaded) Build(); };
            t.Start();
        }

        // The animations of a section (Motion.All): on/off and Slower / Normal / Faster each, the same keys on the Animations page
        void AnimRows(string section, string header)
        {
            var rows = Motion.All.Where(a => a.Section == section).Select(a =>
            {
                string speedKey = "anim_" + a.Id + "_speed";
                int at = Array.IndexOf(Motion.Speeds, Motion.Speed(a.Id));
                var right = new StackPanel { Orientation = Orientation.Horizontal };
                if (a.Look2 != null)
                {
                    string styleKey = "anim_" + a.Id + "_style";
                    var style = Chips(Motion.StyleNames, Motion.Style(a.Id), i => { Settings.Set(styleKey, i); Motion.Restart(); }, 96); // (a running loop takes the new look)
                    style.Margin = new Thickness(0, 0, 10, 0);
                    right.Children.Add(style);
                }
                right.Children.Add(Chips(Motion.SpeedNames, at < 0 ? 1 : at, i => { Settings.Set(speedKey, Motion.Speeds[i]); Motion.Restart(); }, 200));
                Default(speedKey, "1", Motion.Restart);
                if (a.Look2 != null) Default("anim_" + a.Id + "_style", "0", Motion.Restart);
                var sw = Opt("anim_" + a.Id, true);
                sw.Margin = new Thickness(10, 0, 0, 0);
                sw.VerticalAlignment = VerticalAlignment.Center;
                right.Children.Add(sw);
                return Row(a.Name + (a.Live ? " (live)" : ""), a.Look2 == null ? a.Look : "1st: " + a.Look + ". 2nd: " + a.Look2, right);
            }).ToArray();
            if (rows.Length == 0) return;
            Header(header, page != "Animations" ? "Each also on the Animations page" : null);
            Group(rows);
        }

        Border Toggle(string key) { return Opt(key, true); }
        // Two prompts (the key's id, then its secret), then Google's sign-in in the browser
        static string gcalStatus;
        void ConnectGoogle()
        {
            if (GoogleCalendar.HasKey) { SignInGoogle(null, null); return; } // (signed out or expired: the saved key is used again)
            new TextPrompt("Google key: Client ID", "Google Cloud Console > APIs & Services > Credentials > your \"Desktop app\" OAuth client. Paste its Client ID. Esc cancels.", id =>
            {
                id = id.Trim();
                if (id.Length == 0) return;
                new TextPrompt("Google key: Client secret", "Paste the same client's Client secret. Then sign in with Google in the browser that opens.", secret =>
                {
                    secret = secret.Trim();
                    if (secret.Length > 0) SignInGoogle(id, secret);
                }).Show();
            }).Show();
        }

        void SignInGoogle(string id, string secret)
        {
            gcalStatus = "Waiting for the Google sign-in in your browser…";
            if (IsLoaded) Build();
            Action<string> done = err => { gcalStatus = err; if (IsLoaded) Build(); };
            if (id == null) GoogleCalendar.Connect(done); else GoogleCalendar.Connect(id, secret, done);
        }

        Border Opt(string key, bool def) // (App.Apply saves it, then acts on the keys it knows)
        {
            bool on = Settings.On(key, def);
            if (on != def) resets.Add(() => App.Apply(key, def)); // (Reset this page)
            return Switch(on, v => App.Apply(key, v));
        }

        // The "Glass Desktop" sign-in task, switched on or off (schtasks, in the background: it takes a moment)
        static void AutoStart(bool on)
        {
            Settings.Set("autostart", on ? "1" : "0");
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    using (var p = Process.Start(new ProcessStartInfo("schtasks.exe", "/Change /TN \"Glass Desktop\" /" + (on ? "ENABLE" : "DISABLE")) { CreateNoWindow = true, UseShellExecute = false }))
                        if (!p.WaitForExit(10000) || p.ExitCode != 0) Log.Write("sign-in task: schtasks didn't finish");
                }
                catch (Exception e) { Log.Write(e); }
            });
        }

        // macOS switch: accent blue when on
        Border Switch(bool on, Action<bool> set)
        {
            var knob = new Ellipse { Width = 18, Height = 18, Fill = Brushes.White, Margin = new Thickness(2), HorizontalAlignment = on ? HorizontalAlignment.Right : HorizontalAlignment.Left };
            var b = new Border { Width = 38, Height = 22, CornerRadius = new CornerRadius(11), Background = on ? Theme.Accent : Theme.FillHover2, Child = knob, Cursor = Cursors.Hand, Focusable = true };
            Action toggle = () =>
            {
                if (b.Tag != null) return; // (still sliding)
                if (Motion.Flip(b, knob, !on, on ? Theme.FillHover2 : Theme.Accent, "switches", Build)) { try { set(!on); } catch (Exception ex) { Log.Write(ex); } } // (takes effect now, the page redraws once it has slid)
                else Do(() => set(!on));
            };
            b.MouseLeftButtonUp += (s, e) => toggle();
            b.KeyDown += (s, e) =>
            {
                if (e.Key != Key.Space && e.Key != Key.Enter) return;
                e.Handled = true;
                toggle();
            };
            return b;
        }

        // Segmented control; width NaN = the row's full width
        FrameworkElement Chips(string[] names, int on, Action<int> pick, double width)
        {
            var row = new UniformGrid { Rows = 1 };
            for (int i = 0; i < names.Length; i++)
            {
                int k = i;
                var chip = new Border { Height = 26, Margin = new Thickness(2), CornerRadius = new CornerRadius(7), Cursor = Cursors.Hand, Child = Dropdown.Text(names[i], 12.5, Theme.Primary, i == on) };
                ((TextBlock)chip.Child).HorizontalAlignment = HorizontalAlignment.Center;
                if (i == on) chip.Background = Theme.FillHover2; else Theme.Hover(chip, Brushes.Transparent);
                chip.MouseLeftButtonUp += (s, e) => Do(() => pick(k));
                row.Children.Add(chip);
            }
            return new Border { Width = width, CornerRadius = new CornerRadius(9), Background = Theme.Fill, Padding = new Thickness(1), Child = row };
        }

        // Settings > General "Glass colour": a swatch per colour; the three that follow something get a rainbow chip with a symbol
        static string ColourCaption()
        {
            string m = GlassColours.Mode;
            foreach (GlassColours.Choice c in GlassColours.All)
                if (c.Key == m) return c.Name + (m == "default" ? ": the glass as designed" : m == "perapp" ? ": the Dock's app menus, previews and Mission Control" : m == "permenu" ? ": the bar's menus, each its own" : m == "wallpaper" ? ": read when the wallpaper changes" : "") + ". The Glass slider sets how strong";
            return "";
        }

        FrameworkElement ColourChips()
        {
            var wrap = new WrapPanel { Width = 238 };
            string on = GlassColours.Mode;
            foreach (GlassColours.Choice c in GlassColours.All)
            {
                string key = c.Key;
                Brush face;
                string glyph = null;
                if (c.Swatch.HasValue) face = new SolidColorBrush(c.Swatch.Value);
                else if (key == "default") face = Theme.Fill;
                else
                {
                    var g = new LinearGradientBrush { StartPoint = new Point(0, 0), EndPoint = new Point(1, 1) };
                    Color[] stops = { Color.FromRgb(255, 150, 40), Color.FromRgb(240, 90, 150), Color.FromRgb(150, 120, 240), Color.FromRgb(20, 110, 230), Color.FromRgb(40, 195, 130) };
                    for (int i = 0; i < stops.Length; i++) g.GradientStops.Add(new GradientStop(stops[i], i / 4.0));
                    face = g;
                    glyph = key == "wallpaper" ? "\uE91B" : key == "perapp" ? "\uE71D" : "\uE700"; // photo, apps, menu
                }
                var dot = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = face, BorderThickness = new Thickness(1), BorderBrush = Theme.Fill };
                if (glyph != null) dot.Child = Dropdown.Glyph(glyph, 10, Brushes.White);
                else if (key == "default") dot.Child = Dropdown.Glyph("\uE8BB", 9, Theme.Secondary); // (none)
                var ring = new Border { Width = 26, Height = 26, Margin = new Thickness(1), CornerRadius = new CornerRadius(13), BorderThickness = new Thickness(2), Cursor = Cursors.Hand, Child = dot, ToolTip = c.Name,
                    BorderBrush = key == on ? Theme.Primary : Brushes.Transparent, Background = Brushes.Transparent };
                ring.MouseLeftButtonUp += (s, e) => Do(() => GlassColours.Set(key));
                wrap.Children.Add(ring);
            }
            return wrap;
        }

        Border Button(string text, Action run)
        {
            var b = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(12, 4, 12, 5), Background = Theme.FillHover, Cursor = Cursors.Hand, Child = Dropdown.Text(text, 12.5, Theme.Primary, false) };
            b.MouseEnter += (s, e) => b.Background = Theme.FillHover2;
            b.MouseLeave += (s, e) => b.Background = Theme.FillHover;
            if (b.Padding.Left > 0 && Motion.Rich("buttons") && Motion.Style("buttons") == 1) b.Child.SetValue(MarginProperty, b.Padding); // (the ripple layer fills the whole button)
            var press = Motion.Press(b, "buttons");
            b.MouseLeftButtonUp += (s, e) => Do(run, press());
            return b;
        }

        static FrameworkElement Buttons(params FrameworkElement[] list)
        {
            var p = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var b in list) { b.Margin = new Thickness(6, 0, 0, 0); p.Children.Add(b); }
            return p;
        }

        PillSlider TintSlider()
        {
            var tint = new PillSlider("") { Width = 210 };
            tint.Set(GlassWindow.Tint, false);
            tint.Changed = t => { GlassWindow.SetTint(t); DrawLook(); }; // live while you drag, saved once it rests (as in Control Center); the preview follows
            return tint;
        }

        // One lyric source in the order list: its place, Test, up / down, on / off
        string lyricsUrlRefused; // why the last address typed for your lyrics server wasn't saved (shown on its row)

        FrameworkElement LyricRow(string id, int n, int count)
        {
            var parts = new System.Collections.Generic.List<FrameworkElement> { LyricTest(id) };
            if (n > 0) parts.Add(Button("\u2191", () => { LyricSources.Move(id, -1); Lyrics.Forget(); Build(); }));
            if (n < count - 1) parts.Add(Button("\u2193", () => { LyricSources.Move(id, 1); Lyrics.Forget(); Build(); }));
            parts.Add(Opt("lyrics_src_" + id, true));
            string about = id == "script" ? (LyricScript.Path().Length > 0 ? "Yours (below)" : "Not set (below)") : id == "custom" ? (LyricSources.CustomUrl().Length > 0 ? "Yours (below)" : "Not set (below)") : LyricSources.About(id);
            return Row((n + 1) + ".  " + LyricSources.Name(id), about, Buttons(parts.ToArray()));
        }

        // Test: the song playing through just this source; the answer (kind, lines, time) shows beside the button, never logged
        FrameworkElement LyricTest(string id)
        {
            var result = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, MaxWidth = 200, TextTrimming = TextTrimming.CharacterEllipsis };
            var b = Button("Test", () =>
            {
                if (!Media.Has || string.IsNullOrEmpty(Media.Title)) { result.Text = "Play a song first"; return; }
                string t = Media.Title, a = Media.Artist ?? "", al = Media.Album;
                int secs = (int)Math.Round(Media.Duration.TotalSeconds);
                result.Text = "Asking\u2026";
                System.Threading.ThreadPool.QueueUserWorkItem(_ => { string r = LyricSources.Test(id, t, a, secs, al); Dispatcher.BeginInvoke(new Action(() => { result.Text = r; result.ToolTip = r; })); });
            });
            b.Margin = new Thickness(8, 0, 0, 0);
            var p = new StackPanel { Orientation = Orientation.Horizontal };
            p.Children.Add(result);
            p.Children.Add(b);
            return p;
        }

        // Title (and grey caption) on the left, a control on the right
        static FrameworkElement Row(string title, string caption, FrameworkElement right)
        {
            var dp = new DockPanel { Margin = new Thickness(14, 9, 12, 9), MinHeight = 26, Tag = title }; // (Tag: a search result finds its row)
            if (rowSink != null && title != null) rowSink.Add(new[] { rowSink[0][0], title, caption ?? "" }); // (search: [0] is the page's own entry)
            if (right != null)
            {
                right.VerticalAlignment = VerticalAlignment.Center;
                right.Margin = new Thickness(16, 0, 0, 0);
                DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
                dp.Children.Add(right);
            }
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(Dropdown.Text(title, 13, Theme.Primary, false));
            if (caption != null)
            {
                var c = Dropdown.Text(caption, 11.5, Theme.Secondary, false);
                c.TextWrapping = TextWrapping.Wrap;
                c.Margin = new Thickness(0, 1, 0, 0);
                text.Children.Add(c);
            }
            dp.Children.Add(text);
            return dp;
        }

        // Title row with a full-width control under it (chips too wide for the right side)
        static FrameworkElement Wide(string title, string caption, FrameworkElement control)
        {
            var s = new StackPanel();
            s.Children.Add(Row(title, caption, null));
            control.Margin = new Thickness(12, 0, 12, 12);
            s.Children.Add(control);
            return s;
        }

        // macOS's grouped rows: a rounded card, thin lines between rows
        void Group(params FrameworkElement[] rows)
        {
            var stack = new StackPanel();
            for (int i = 0; i < rows.Length; i++)
            {
                if (i > 0) stack.Children.Add(new Rectangle { Height = 0.5, Fill = Theme.FillHover2, Margin = new Thickness(14, 0, 0, 0) }); // (a hairline: one pixel at 200%)
                stack.Children.Add(rows[i]);
            }
            pane.Children.Add(new Border { CornerRadius = new CornerRadius(12), Background = Theme.Fill, BorderBrush = Theme.FillHover, BorderThickness = new Thickness(0.5), Margin = new Thickness(0, 0, 0, 14), Child = stack, ClipToBounds = true });
        }

        void Header(string title, string caption)
        {
            var t = Dropdown.Text(title, 13, Theme.Primary, true);
            t.Margin = new Thickness(4, 6, 0, 0);
            t.Tag = title;
            if (rowSink != null) rowSink.Add(new[] { rowSink[0][0], title, caption ?? "" });
            pane.Children.Add(t);
            if (caption != null) Note(caption);
        }

        void Note(string text)
        {
            var t = Dropdown.Text(text, 11.5, Theme.Secondary, false);
            t.TextWrapping = TextWrapping.Wrap;
            t.Margin = new Thickness(4, 2, 0, 8);
            pane.Children.Add(t);
        }
    }
}
