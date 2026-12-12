// The Apps grid (Alt+F1, the dock's Apps button): a big search pill (results appear in the grid as you type), category chips
// (All / Recent / Games / Office / Tools), pages of 6 columns with dots (wheel, arrows, or drag the background to swipe), folders
// (Office, Adobe... made from the app names, and your own: drag one app onto another), a blue dot on apps new in the last 3 days.
// Smooth by construction: every tile and page is placed once; changes (a filter, a swipe, a merge) only move/fade pictures
// (a translate per tile, one translate for the whole strip), never run layout per frame.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public class Launchpad : GlassWindow
    {
        const int Cols = 6;
        const double TileW = 140, TileH = 134;
        static readonly string[] ChipNames = { "All", "Recent", "Games", "Office", "Tools" };
        static int IconPx { get { return (int)Math.Round(72 * App.SystemDpi); } } // the icon is 72 units: read at exactly that many pixels, so it is never re-scaled

        class Folder { public string Name; public List<AppEntry> Apps = new List<AppEntry>(); public int Slot; /* 0: made from the names, not saved */ }

        class Cell
        {
            public Grid Tile;               // the hit area; its translate is the move between layouts
            public Grid Body;               // the pictures (the opening's grow and fade go on these)
            public AppEntry App; public Folder Folder; public Image Img;
            public FrameworkElement Plate;  // what swells when something is dragged over it
            public Point At; public bool On;
            public readonly TranslateTransform Move = new TranslateTransform();
        }

        readonly TextBox box = new TextBox();
        readonly Canvas strip = new Canvas();                 // every page side by side; one translate slides them
        readonly TranslateTransform slide = new TranslateTransform();
        readonly StackPanel dots = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 12, 0, 0), Height = 14 };
        readonly Border[] chipBtn = new Border[5];
        readonly TextBlock[] chipTxt = new TextBlock[5];
        readonly TextBlock empty = new TextBlock { Text = "Nothing here yet", FontFamily = Theme.Text, FontSize = 16, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 90, 0, 0), Visibility = Visibility.Collapsed, IsHitTestVisible = false };
        readonly Canvas over = new Canvas { Visibility = Visibility.Collapsed }; // the folder in place, and the picture that follows the mouse in a drag
        readonly DispatcherTimer typing = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(90) };
        readonly DispatcherTimer idle = new DispatcherTimer { Interval = TimeSpan.FromMinutes(IdleMinutes) }; // hidden this long: closed (see HideAnimated)
        const int IdleMinutes = 2;
        readonly DispatcherTimer shrink = new DispatcherTimer { Interval = TimeSpan.FromSeconds(8) }; // hidden this long: made 1x1 (see HideAnimated)
        double fullW, fullH; bool shrunk;
        readonly List<Cell> cells = new List<Cell>();
        readonly Dictionary<string, Cell> byId = new Dictionary<string, Cell>(StringComparer.OrdinalIgnoreCase);
        readonly Dictionary<Folder, Cell> folderCell = new Dictionary<Folder, Cell>();
        Dictionary<string, Folder> memberOf = new Dictionary<string, Folder>(StringComparer.OrdinalIgnoreCase);
        HashSet<string> gameIds = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        List<Cell> shown = new List<Cell>();                  // what the grid shows now, in order
        Border viewport;
        double stride, left;                                  // a page is as wide as the screen; the 6 columns are centred in it
        int perPage, page, pages = 1, chip, menuAsk, slideGen;
        string query = "", builtFor;
        bool hiding;
        static bool logged;
        public static bool Quiet; // the self-check / bench only: opens far off screen and never takes the foreground

        public Launchpad()
        {
            Closed += (s, e) => { idle.Stop(); shrink.Stop(); App.LaunchpadClosed(this); };
            Topmost = true;
            RoundCorners = false;
            FlatGlass = true; // (a plain tint over the blurred screen, drawn by the GPU; Hidden between openings, Closed after IdleMinutes unused so its graphics memory is let go)
            MotionArea = "apps_open";
            AllowsTransparency = false; // full screen anyway; a see-through window this big is copied by the CPU every frame (the lag)
            Milk = -0.18;
            Soften = 10;
            Root.VerticalAlignment = VerticalAlignment.Stretch;
            Sheet.BorderThickness = new Thickness(0);
            Sheet.CornerRadius = new CornerRadius(0);
            Sheet.Background = Brushes.Transparent; // hit-testing everywhere, so clicking empty space closes
            Left = Quiet ? -32000 : 0; Top = Quiet ? -32000 : 0; ShowActivated = !Quiet;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;
            fullW = Width; fullH = Height;
            stride = Width;
            left = (stride - Cols * TileW) / 2;
            int rows = Math.Max(2, (int)((Height - 190 - 70) / TileH)); // (the pill, chips and dots take what is left of the screen)
            perPage = rows * Cols;

            var col = new StackPanel { Margin = new Thickness(0, 40, 0, 0) };
            col.Children.Add(MakePill());
            col.Children.Add(MakeChips());
            strip.Height = rows * TileH;
            strip.RenderTransform = slide;
            viewport = new Border { ClipToBounds = true, Height = rows * TileH, Margin = new Thickness(0, 22, 0, 0), Child = strip };
            var vp = new Grid();
            vp.Children.Add(viewport);
            vp.Children.Add(empty);
            col.Children.Add(vp);
            col.Children.Add(dots);
            Root.Children.Add(col);
            Root.Children.Add(over);

            box.TextChanged += (s, e) => { typing.Stop(); typing.Start(); };
            typing.Tick += (s, e) => { typing.Stop(); query = box.Text.Trim(); page = 0; GoTo(0, false); Relayout(true); };
            idle.Tick += (s, e) => { idle.Stop(); if (IsVisible) return; Close(); TrimSoon(); Rearm(); };
            shrink.Tick += (s, e) => Shrink();
            SetupSwipe();
            PreviewMouseWheel += (s, e) => { Wheel(e.Delta); e.Handled = true; };
            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => AppMenu.OnDeactivated(this, HideAnimated, () => hiding);
        }

        // ---------------------------------------------------------------- pieces

        FrameworkElement MakePill()
        {
            var pill = new Border { Width = 460, Height = 46, CornerRadius = new CornerRadius(23), Background = Theme.Fill, BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), HorizontalAlignment = HorizontalAlignment.Center };
            var g = new Grid();
            var hint = new TextBlock { Text = "Search", FontFamily = Theme.Text, FontSize = 15, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(48, 0, 0, 0), IsHitTestVisible = false };
            var glyph = Dropdown.Glyph("", 15, Theme.Secondary);
            glyph.HorizontalAlignment = HorizontalAlignment.Left; glyph.VerticalAlignment = VerticalAlignment.Center; glyph.Margin = new Thickness(18, 0, 0, 0);
            box.FontFamily = Theme.Text; box.FontSize = 15; box.Foreground = Theme.Primary; box.CaretBrush = Theme.Primary;
            box.Background = Brushes.Transparent; box.BorderThickness = new Thickness(0); box.VerticalAlignment = VerticalAlignment.Center;
            box.Margin = new Thickness(46, 0, 16, 0); box.FocusVisualStyle = null;
            box.TextChanged += (s, e) => hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Hidden;
            g.Children.Add(glyph); g.Children.Add(hint); g.Children.Add(box);
            pill.Child = g;
            pill.MouseLeftButtonDown += (s, e) => { Keyboard.Focus(box); e.Handled = true; };
            pill.MouseLeftButtonUp += (s, e) => e.Handled = true;
            return pill;
        }

        FrameworkElement MakeChips()
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 16, 0, 0) };
            for (int i = 0; i < ChipNames.Length; i++)
            {
                int k = i;
                chipTxt[i] = new TextBlock { Text = ChipNames[i], FontFamily = Theme.Text, FontSize = 13.5 };
                chipBtn[i] = new Border { CornerRadius = new CornerRadius(16), Padding = new Thickness(16, 6, 16, 7), Margin = new Thickness(3, 0, 3, 0), Cursor = Cursors.Hand, Background = Brushes.Transparent, Child = chipTxt[i] };
                chipBtn[i].MouseLeftButtonDown += (s, e) => e.Handled = true;
                chipBtn[i].MouseLeftButtonUp += (s, e) => { e.Handled = true; SetChip(k); };
                row.Children.Add(chipBtn[i]);
            }
            return row;
        }

        void SetChip(int k)
        {
            CloseFolder(true);
            chip = k;
            if (box.Text.Length > 0) { typing.Stop(); box.Text = ""; query = ""; } // (a chip leaves the search)
            page = 0; GoTo(0, false);
            Relayout(true);
            Keyboard.Focus(box);
        }

        void ShowChips()
        {
            for (int i = 0; i < chipBtn.Length; i++)
            {
                bool on = i == chip && query.Length == 0;
                chipBtn[i].Background = on ? Theme.Fill : Brushes.Transparent;
                chipTxt[i].Foreground = on ? Theme.Primary : Theme.Secondary;
            }
        }

        // ---------------------------------------------------------------- opening and closing

        public void Toggle()
        {
            if (IsVisible && !hiding) { HideAnimated(); return; }
            var clock = System.Diagnostics.Stopwatch.StartNew();
            idle.Stop(); shrink.Stop();
            if (!IsVisible && hiding && Stale()) { Close(); App.Launchpad.Toggle(); return; } // (the screen's size or scale changed since: a kept window would keep the old one)
            if (shrunk) { Width = fullW; Height = fullH; shrunk = false; } // (made 1x1 while hidden: full size again before it shows)
            if (!IsVisible && hiding) Settle(); // (a window kept from the last opening: what that left half-done is put back)
            hiding = false;
            Shown = true;
            Catalog.Freshen();
            long t0 = clock.ElapsedMilliseconds, t1, t2, t3, t4;
            if (AppsKey() != builtFor) Build();
            t1 = clock.ElapsedMilliseconds;
            chip = 0; query = ""; box.Text = ""; typing.Stop(); page = 0; // (typing.Stop: clearing the box starts its pause, and a stale search would lay out again mid-opening)
            GoTo(0, false);
            Relayout(false);
            t2 = clock.ElapsedMilliseconds;
            GpuMemory.Used = true;
            new System.Windows.Interop.WindowInteropHelper(this).EnsureHandle(); // (the window exists before its first screen read: Refresh does nothing without it)
            Refresh(); // a fresh read of the screen before it shows
            t3 = clock.ElapsedMilliseconds;
            Show();
            long s1 = clock.ElapsedMilliseconds;
            if (!Quiet) { Native.TakeForeground(Handle); Activate(); Keyboard.Focus(box); }
            t4 = clock.ElapsedMilliseconds;
            SpringIn(1.06);
            if (Motion.Rich("apps_open")) Stagger();
            if (!logged) Log.Write("apps grid: first opening took " + clock.ElapsedMilliseconds + " ms (freshen " + t0 + ", build " + (t1 - t0) + ", layout " + (t2 - t1) + ", screen read " + (t3 - t2) + ", show " + (s1 - t3) + ", foreground " + (t4 - s1) + ", animations " + (clock.ElapsedMilliseconds - t4) + ")"); // (timings only, once per session: no names)
            logged = true;
        }

        // The picked opening: icons grow 0.6 -> 1 and fade in, 220 ms each, row after row (~30 ms apart), all within 350 ms.
        // Only the first page; a row shares one scale and one fade clock, and lets go of them when done. The fade goes on
        // the pictures, not the tile: a single picture fades as is, a whole tile needed a layer of its own each.
        int staggerGen; bool staggerLive;
        void Stagger()
        {
            int gen = ++staggerGen; staggerLive = true;
            var tiles = shown.Take(perPage).Select(c => c.Body).ToList();
            int rows = (tiles.Count + Cols - 1) / Cols;
            int each = Motion.Ms("apps_open", 220), total = Motion.Ms("apps_open", 350);
            double gap = rows > 1 ? Math.Min(Motion.Ms("apps_open", 30), (total - each) / (double)(rows - 1)) : 0;
            for (int r = 0; r < rows; r++)
            {
                var row = tiles.Skip(r * Cols).Take(Cols).ToList();
                bool last = r == rows - 1;
                var begin = TimeSpan.FromMilliseconds(r * gap);
                var st = new ScaleTransform(0.6, 0.6); // (the base values hold the row back until its turn)
                var grow = new DoubleAnimation(0.6, 1, TimeSpan.FromMilliseconds(each)) { BeginTime = begin, EasingFunction = Motion.Decelerate };
                var fade = new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(each)) { BeginTime = begin, EasingFunction = Motion.Standard }.CreateClock();
                foreach (Panel t in row)
                {
                    t.RenderTransformOrigin = new Point(0.5, 0.5); t.RenderTransform = st;
                    foreach (UIElement c in t.Children) { c.Opacity = 0; c.ApplyAnimationClock(OpacityProperty, fade); }
                }
                fade.Completed += (s, e) =>
                {
                    if (gen != staggerGen) return; // (opened again meanwhile: the new opening owns the tiles)
                    if (last) staggerLive = false;
                    foreach (Panel t in row)
                    {
                        t.RenderTransform = null;
                        foreach (UIElement c in t.Children) { c.ApplyAnimationClock(OpacityProperty, null); c.Opacity = 1; }
                    }
                };
                st.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
                st.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
            }
        }

        // Hidden, not closed, between openings: a new full-screen window for every opening cost 100-1000 ms (its graphics surfaces made
        // again) and left ~7 MB of the process's memory behind each time (measured over 10 openings); the UI thread also sat in the
        // driver while one was torn down and the next made. Unused for IdleMinutes it is closed after all (a hidden full-screen window
        // keeps tens of MB of graphics memory). The working set is trimmed then, not at every close: that made the next opening fault it all back in.
        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            hiding = true;
            Shown = false;
            SpringOut(1.04, () => { Hide(); idle.Start(); shrink.Start(); TrimSoon(); });
        }

        // Hidden a few seconds: 1x1, which frees the window's graphics surfaces (a hidden full-screen one kept ~50 MB of shared GPU memory; measured 50 -> 7 MB)
        void Shrink() { shrink.Stop(); if (!IsVisible && !shrunk) { shrunk = true; Width = 1; Height = 1; } }

        // The window Windows has, not WPF's Width: null when it is the screen's size (a 1x1 one would give the backdrop a 1x1 capture)
        internal static string RealSize(Window w)
        {
            RECT r;
            if (!Native.GetWindowRect(new System.Windows.Interop.WindowInteropHelper(w).Handle, out r)) return "no window rectangle";
            double sw = SystemParameters.PrimaryScreenWidth * ((GlassWindow)w).Dpi, sh = SystemParameters.PrimaryScreenHeight * ((GlassWindow)w).Dpi;
            return Math.Abs(r.Width - sw) <= 2 && Math.Abs(r.Height - sh) <= 2 ? null : "the window is " + r.Width + "x" + r.Height + ", not the screen's size";
        }

        bool Stale() { return fullW != SystemParameters.PrimaryScreenWidth || fullH != SystemParameters.PrimaryScreenHeight || Math.Abs(Dpi - ScreenDpi()) > 0.01; }
        public static double ScreenDpi() { using (var g = System.Drawing.Graphics.FromHwnd(IntPtr.Zero)) return g.DpiX / 96.0; }

        // What a hidden window may have been left in the middle of: a folder, a drag, a swipe, a menu ask, the opening's grow and fade
        void Settle()
        {
            CloseFolder(true);
            if (dragging) { dragging = false; over.Children.Clear(); over.Visibility = Visibility.Collapsed; ghost = null; }
            if (pressed != null) { pressed.Plate.Opacity = 1; pressed.Tile.ReleaseMouseCapture(); pressed = null; }
            Swell(dropOn, false); dropOn = null; swiping = false; swiped = false; menuAsk++; wheelAcc = 0; typing.Stop();
            if (staggerLive)
            {
                staggerGen++; staggerLive = false;
                foreach (Cell c in cells)
                {
                    c.Body.RenderTransform = null;
                    foreach (UIElement u in c.Body.Children) { u.ApplyAnimationClock(OpacityProperty, null); u.Opacity = 1; }
                }
            }
        }

        // The working set is trimmed once nothing has opened for a while (the Apps grid and Mission Control share this one timer)
        public static bool Shown; // the Apps grid is on screen
        static readonly DispatcherTimer trim = MakeTrim();
        static DispatcherTimer MakeTrim()
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(60) };
            t.Tick += (s, e) =>
            {
                t.Stop();
                if (Shown || MissionControl.Showing || System.Windows.Application.Current.Windows.Cast<Window>().Any(w => w.IsActive)) { t.Start(); return; } // (something of Glass's is in use: a trim now would make it stall; try again in a minute)
                Native.TrimMemory();
            };
            return t;
        }
        public static void TrimSoon() { trim.Stop(); trim.Start(); }

        // The next opening's window made ahead, when nothing else is going on (the tiles built and the window handle, no graphics
        // memory yet): the first opening was blocked ~600 ms. Once after start, and again a few seconds after each close.
        bool warmed;
        public static void Prewarm()
        {
            try { if (Glass.Focus.GameHold() == null) App.Launchpad.WarmUp(); } // (a game is running: the opening makes it instead)
            catch (Exception e) { Log.Write(e); }
        }

        void WarmUp()
        {
            if (warmed || IsVisible) return;
            warmed = true;
            if (AppsKey() != builtFor) Build();
            new System.Windows.Interop.WindowInteropHelper(this).EnsureHandle();
            Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.ApplicationIdle, new Action(Native.TrimMemory));
        }

        static void Rearm()
        {
            var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
            t.Tick += (s, e) => { t.Stop(); Prewarm(); };
            t.Start();
        }

        // --perf only: the strip dragged by a number of units
        public double ScrollOffset { get { return -slide.X; } }
        public void PerfScroll(double dy)
        {
            slide.BeginAnimation(TranslateTransform.XProperty, null);
            slide.X = Math.Max(-(pages - 1) * stride, Math.Min(0, slide.X - dy));
        }

        // ---------------------------------------------------------------- the apps

        // Real apps only (the Tools chip has the Windows admin tools and vendor utilities); never the ones you hid
        static HashSet<string> hidden;
        static HashSet<string> Hidden
        {
            get
            {
                if (hidden == null) hidden = new HashSet<string>(Settings.Get("apps_hidden", "").Split('|').Where(x => x.Length > 0), StringComparer.OrdinalIgnoreCase);
                return hidden;
            }
        }

        static List<AppEntry> Live() { return Catalog.Apps.Where(a => !Hidden.Contains(a.Id)).ToList(); }

        string AppsKey()
        {
            var sb = new System.Text.StringBuilder();
            foreach (AppEntry a in Live()) sb.Append(a.Id).Append('\t').Append(a.Name).Append('\n');
            for (int n = 1; n <= 24; n++) sb.Append(Settings.Get("apps_folder_" + n, "")).Append('\n');
            return sb.ToString();
        }

        void Build()
        {
            builtFor = AppsKey();
            strip.Children.Clear(); cells.Clear(); byId.Clear(); folderCell.Clear(); shown.Clear();
            List<AppEntry> apps = Live();
            var added = FirstSeen(apps);
            var apById = new Dictionary<string, AppEntry>(StringComparer.OrdinalIgnoreCase);
            foreach (AppEntry a in apps) apById[a.Id] = a;
            gameIds = new HashSet<string>(apps.Where(IsGame).Select(a => a.Id), StringComparer.OrdinalIgnoreCase);
            foreach (AppEntry a in apps)
            {
                Cell c = MakeApp(a, added);
                cells.Add(c); byId[a.Id] = c;
            }
            // folders: the ones you made first, then the ones the names suggest (never from the tools)
            var user = UserFolders(apById);
            memberOf = new Dictionary<string, Folder>(StringComparer.OrdinalIgnoreCase);
            foreach (Folder f in user) foreach (AppEntry a in f.Apps) memberOf[a.Id] = f;
            var all = new List<Folder>(user);
            all.AddRange(AutoFolders(apps.Where(a => !a.Tool && !memberOf.ContainsKey(a.Id)).ToList()));
            foreach (Folder f in all)
            {
                foreach (AppEntry a in f.Apps) memberOf[a.Id] = f;
                Cell c = MakeFolder(f);
                cells.Add(c); folderCell[f] = c;
            }
        }

        Cell MakeApp(AppEntry app, Dictionary<string, int> added)
        {
            var c = new Cell { App = app };
            c.Img = new Image { Width = 72, Height = 72, Margin = new Thickness(0, 12, 0, 0), VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            RenderOptions.SetBitmapScalingMode(c.Img, BitmapScalingMode.HighQuality);
            c.Plate = c.Img;
            c.Body = new Grid { Width = TileW, Height = TileH };
            c.Body.Children.Add(c.Img);
            c.Body.Children.Add(Label(app.Name));
            if (IsNew(app, added))
                c.Body.Children.Add(new Ellipse { Width = 11, Height = 11, Fill = new SolidColorBrush(Color.FromRgb(10, 132, 255)), Stroke = new SolidColorBrush(Color.FromArgb(160, 0, 0, 0)), StrokeThickness = 1.5, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(TileW / 2 + 24, 10, 0, 0), IsHitTestVisible = false });
            Finish(c);
            // Icons come from background threads (IconWorker), top row first: opening and swiping never wait on them
            IconWorker.Get(app.Parsing, IconPx, src => c.Img.Source = src);
            return c;
        }

        Cell MakeFolder(Folder f)
        {
            var c = new Cell { Folder = f };
            var plate = new Border { Width = 72, Height = 72, CornerRadius = new CornerRadius(18), Background = Theme.FillHover, Margin = new Thickness(0, 12, 0, 0), VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            var mini = new UniformGrid { Rows = 2, Columns = 2, Margin = new Thickness(8) };
            foreach (AppEntry a in f.Apps.Take(4))
            {
                var im = new Image { Margin = new Thickness(2) };
                RenderOptions.SetBitmapScalingMode(im, BitmapScalingMode.HighQuality);
                mini.Children.Add(im);
                IconWorker.Get(a.Parsing, IconPx, src => im.Source = src); // (the same picture the grid has, drawn small)
            }
            plate.Child = mini;
            c.Plate = plate;
            c.Body = new Grid { Width = TileW, Height = TileH };
            c.Body.Children.Add(plate);
            c.Body.Children.Add(Label(f.Name));
            Finish(c);
            return c;
        }

        static TextBlock Label(string text)
        {
            return new TextBlock
            {
                Text = text, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Top,
                TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(8, 94, 8, 0), IsHitTestVisible = false
            };
        }

        void Finish(Cell c)
        {
            c.Tile = new Grid { Width = TileW, Height = TileH, Background = Brushes.Transparent, RenderTransform = c.Move, Visibility = Visibility.Collapsed };
            c.Tile.Children.Add(c.Body);
            Wire(c);
            strip.Children.Add(c.Tile);
        }

        // ---------------------------------------------------------------- what is in the grid

        List<Cell> Items()
        {
            if (query.Length > 0)
                return cells.Where(c => c.App != null).Select(c => new KeyValuePair<Cell, int>(c, Search.ScoreName(c.App.Name, query))).Where(k => k.Value > 0)
                    .OrderByDescending(k => k.Value).ThenBy(k => k.Key.App.Name, StringComparer.CurrentCultureIgnoreCase).Select(k => k.Key).ToList();
            switch (chip)
            {
                case 1: return Recents.All().Select(r => { Cell c; return byId.TryGetValue(r.Key, out c) ? c : null; }).Where(c => c != null).ToList();
                case 2: return cells.Where(c => c.App != null && gameIds.Contains(c.App.Id)).ToList();
                case 3: return cells.Where(c => c.App != null && !c.App.Tool && OfficeName.IsMatch(c.App.Name)).ToList();
                case 4: return cells.Where(c => c.App != null && c.App.Tool).ToList();
            }
            var list = new List<Cell>();
            var seen = new HashSet<Folder>();
            foreach (Cell c in cells.Where(x => x.App != null && !x.App.Tool))
            {
                Folder f;
                if (memberOf.TryGetValue(c.App.Id, out f)) { if (seen.Add(f)) list.Add(folderCell[f]); }
                else list.Add(c);
            }
            return list;
        }

        // Places every tile once; a tile that stays slides from where it was (a translate, no layout per frame), a new one fades in
        void Relayout(bool animate)
        {
            List<Cell> items = Items();
            shown = items;
            pages = Math.Max(1, (items.Count + perPage - 1) / perPage);
            if (page >= pages) page = pages - 1;
            var keep = new HashSet<Cell>(items);
            bool fx = animate && Motion.On("apps_open") && IsVisible;
            foreach (Cell c in cells) if (c.On && !keep.Contains(c)) { c.On = false; c.Tile.Visibility = Visibility.Collapsed; }
            for (int i = 0; i < items.Count; i++)
            {
                Cell c = items[i];
                int pg = i / perPage, k = i % perPage;
                var to = new Point(pg * stride + left + (k % Cols) * TileW, (k / Cols) * TileH);
                Point from = c.At; bool was = c.On;
                double ox = c.Move.X, oy = c.Move.Y; // (still sliding from an earlier change: carry on from there)
                c.At = to;
                Canvas.SetLeft(c.Tile, to.X); Canvas.SetTop(c.Tile, to.Y);
                c.Tile.Visibility = Visibility.Visible; c.On = true;
                bool near = OnScreen(to.X) || OnScreen(from.X);
                if (fx && was && near)
                {
                    int ms = Motion.Ms("apps_open", 320);
                    c.Move.BeginAnimation(TranslateTransform.XProperty, Motion.Held(from.X - to.X + ox, 0, 0, ms, Motion.EmphasizedDecelerate));
                    c.Move.BeginAnimation(TranslateTransform.YProperty, Motion.Held(from.Y - to.Y + oy, 0, 0, ms, Motion.EmphasizedDecelerate));
                }
                else
                {
                    c.Move.BeginAnimation(TranslateTransform.XProperty, null); c.Move.BeginAnimation(TranslateTransform.YProperty, null);
                    c.Move.X = 0; c.Move.Y = 0;
                    if (fx && !was && OnScreen(to.X)) c.Tile.BeginAnimation(OpacityProperty, Motion.Held(0, 1, 0, Motion.Ms("apps_open", 200), Motion.Decelerate));
                    else c.Tile.BeginAnimation(OpacityProperty, null);
                }
            }
            Near(false);
            empty.Visibility = items.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            ShowChips();
            ShowDots();
        }

        // Only the pages next to the one in view are laid out and drawn; a slide across several pages shows them all until it lands
        void Near(bool all)
        {
            for (int i = 0; i < shown.Count; i++)
                shown[i].Tile.Visibility = all || Math.Abs(i / perPage - page) <= 1 ? Visibility.Visible : Visibility.Collapsed;
        }

        bool OnScreen(double x) { return x + slide.X > -TileW && x + slide.X < stride; }

        void ShowDots()
        {
            dots.Children.Clear();
            if (pages < 2) return;
            for (int i = 0; i < pages; i++)
            {
                int k = i;
                var d = new Border { Width = 14, Height = 14, Background = Brushes.Transparent, Cursor = Cursors.Hand, Child = new Ellipse { Width = 8, Height = 8, Fill = i == page ? Theme.Primary : Theme.Faint } };
                d.MouseLeftButtonDown += (s, e) => e.Handled = true;
                d.MouseLeftButtonUp += (s, e) => { e.Handled = true; GoTo(k, true); };
                dots.Children.Add(d);
            }
        }

        // ---------------------------------------------------------------- pages

        void GoTo(int p, bool animate)
        {
            page = Math.Max(0, Math.Min(pages - 1, p));
            double target = -page * stride;
            int gen = ++slideGen;
            if (animate && Motion.On("apps_open"))
            {
                double cur = slide.X;
                Near(true);
                slide.X = target; // (the base value; the animation shows the way there)
                var a = Motion.Held(cur, target, 0, Motion.Ms("apps_open", 380), Motion.EmphasizedDecelerate);
                a.Completed += (s, e) => { if (gen != slideGen) return; slide.BeginAnimation(TranslateTransform.XProperty, null); slide.X = target; Near(false); };
                slide.BeginAnimation(TranslateTransform.XProperty, a);
            }
            else { slide.BeginAnimation(TranslateTransform.XProperty, null); slide.X = target; Near(false); }
            for (int i = 0; i < dots.Children.Count; i++) ((Ellipse)((Border)dots.Children[i]).Child).Fill = i == page ? Theme.Primary : Theme.Faint;
        }

        int wheelAcc; DateTime wheelLock;
        void Wheel(int delta)
        {
            if (folderOpen || DateTime.UtcNow < wheelLock) return;
            wheelAcc += delta;
            if (Math.Abs(wheelAcc) < 60) return; // (a touchpad sends many small steps: one page per swipe)
            GoTo(page + (wheelAcc < 0 ? 1 : -1), true);
            wheelAcc = 0;
            wheelLock = DateTime.UtcNow.AddMilliseconds(280);
        }

        // Drag the background to swipe; a click on it (no drag) closes
        bool swiping, swiped; double swipeFrom, swipeBase;
        void SetupSwipe()
        {
            Sheet.MouseLeftButtonDown += (s, e) =>
            {
                if (folderOpen) return;
                swiping = true; swiped = false;
                swipeFrom = e.GetPosition(this).X;
                slideGen++; double cur = slide.X; slide.BeginAnimation(TranslateTransform.XProperty, null); slide.X = cur; swipeBase = cur;
                Mouse.Capture(Sheet);
            };
            Sheet.MouseMove += (s, e) =>
            {
                if (!swiping) return;
                double dx = e.GetPosition(this).X - swipeFrom;
                if (Math.Abs(dx) > 6) swiped = true;
                if (swiped) slide.X = Math.Max(-(pages - 1) * stride - 80, Math.Min(80, swipeBase + dx));
            };
            // the way back for "Hide from Apps"
            Sheet.MouseRightButtonUp += (s, e) =>
            {
                if (folderOpen || Hidden.Count == 0) return;
                Point p = PointToScreen(e.GetPosition(this));
                GlassMenu.Show(new List<GlassMenu.Row> { new GlassMenu.Row("Show hidden apps (" + Hidden.Count + ")", () => { Hidden.Clear(); Settings.Set("apps_hidden", ""); Rebuild(); }) }, new Point(p.X / Dpi, p.Y / Dpi), false);
                e.Handled = true;
            };
            Sheet.MouseLeftButtonUp += (s, e) =>
            {
                if (!swiping) return;
                swiping = false; Mouse.Capture(null);
                if (!swiped) { HideAnimated(); return; }
                double dx = e.GetPosition(this).X - swipeFrom;
                GoTo(dx < -stride / 7 ? page + 1 : dx > stride / 7 ? page - 1 : page, true);
            };
        }

        void OnKey(object s, KeyEventArgs e)
        {
            if (e.Key == Key.Escape) { if (folderOpen) CloseFolder(false); else HideAnimated(); e.Handled = true; }
            else if (e.Key == Key.Enter)
            {
                if (typing.IsEnabled) { typing.Stop(); query = box.Text.Trim(); page = 0; GoTo(0, false); Relayout(false); } // (Enter inside the typing pause: search what is in the box now)
                Cell first = shown.FirstOrDefault();
                if (first != null) Click(first);
                e.Handled = true;
            }
            else if (e.Key == Key.PageDown || (e.Key == Key.Right && box.Text.Length == 0)) { GoTo(page + 1, true); e.Handled = true; }
            else if (e.Key == Key.PageUp || (e.Key == Key.Left && box.Text.Length == 0)) { GoTo(page - 1, true); e.Handled = true; }
        }

        // ---------------------------------------------------------------- a tile: click, drag (to make a folder), right-click

        Cell pressed, dropOn; bool dragging; Point pressAt, vpOrigin; Image ghost;

        void Wire(Cell c)
        {
            c.Tile.MouseLeftButtonDown += (s, e) =>
            {
                if (folderOpen) return;
                pressed = c; dragging = false; pressAt = e.GetPosition(Root);
                c.Plate.Opacity = 0.6;
                c.Tile.CaptureMouse();
                e.Handled = true;
            };
            c.Tile.MouseMove += (s, e) =>
            {
                if (pressed != c || e.LeftButton != MouseButtonState.Pressed) return;
                Point p = e.GetPosition(Root);
                if (!dragging && c.App != null && chip == 0 && query.Length == 0 && (p - pressAt).Length > 8) BeginDrag(c);
                if (dragging) DragMove(p);
            };
            c.Tile.MouseLeftButtonUp += (s, e) =>
            {
                if (pressed != c) return;
                c.Tile.ReleaseMouseCapture();
                c.Plate.Opacity = 1;
                pressed = null;
                if (dragging) { EndDrag(c); e.Handled = true; return; }
                e.Handled = true;
                if (c.Tile.IsMouseOver) Click(c);
            };
            c.Tile.MouseRightButtonUp += (s, e) =>
            {
                if (c.App != null) AppMenuFor(c.App, c.Tile, c.Folder);
                else if (c.Folder.Slot > 0)
                {
                    Point p = c.Tile.PointToScreen(new Point(TileW / 2, TileH - 10));
                    GlassMenu.Show(new List<GlassMenu.Row>
                    {
                        new GlassMenu.Row("Open", () => OpenFolder(c)),
                        new GlassMenu.Row("Ungroup", () => { Settings.Set("apps_folder_" + c.Folder.Slot, ""); Rebuild(); }),
                    }, new Point(p.X / Dpi, p.Y / Dpi), false);
                }
                e.Handled = true;
            };
        }

        void Click(Cell c)
        {
            if (c.Folder != null) { OpenFolder(c); return; }
            Launch(c.App);
        }

        // Launching: the grid goes; for a game it is closed at once, not kept hidden (its graphics memory would stay into the game)
        void Launch(AppEntry app)
        {
            HideAnimated();
            Catalog.Launch(app);
            if (!IsVisible && gameIds.Contains(app.Id)) { idle.Stop(); Close(); TrimSoon(); Rearm(); }
        }

        void BeginDrag(Cell c)
        {
            dragging = true;
            vpOrigin = viewport.TranslatePoint(new Point(0, 0), Root);
            ghost = new Image { Width = 72, Height = 72, Source = c.Img.Source, IsHitTestVisible = false, Opacity = 0.92, RenderTransform = new TranslateTransform() };
            over.Children.Add(ghost);
            over.Visibility = Visibility.Visible;
            c.Plate.Opacity = 0.25;
        }

        void DragMove(Point p)
        {
            var t = (TranslateTransform)ghost.RenderTransform;
            t.X = p.X - 36; t.Y = p.Y - 36;
            Cell hit = null;
            foreach (Cell c in shown)
            {
                if (c == pressed || !c.On) continue;
                double x = vpOrigin.X + slide.X + c.At.X, y = vpOrigin.Y + c.At.Y;
                if (new Rect(x + 20, y, TileW - 40, TileH - 20).Contains(p)) { hit = c; break; }
            }
            if (hit == dropOn) return;
            Swell(dropOn, false); dropOn = hit; Swell(hit, true);
        }

        static void Swell(Cell c, bool on)
        {
            if (c == null) return;
            var st = c.Plate.RenderTransform as ScaleTransform;
            if (st == null) { st = new ScaleTransform(1, 1); c.Plate.RenderTransformOrigin = new Point(0.5, 0.5); c.Plate.RenderTransform = st; }
            var a = new DoubleAnimation(on ? 1.18 : 1, TimeSpan.FromMilliseconds(140)) { EasingFunction = Motion.Decelerate };
            st.BeginAnimation(ScaleTransform.ScaleXProperty, a); st.BeginAnimation(ScaleTransform.ScaleYProperty, a);
        }

        void EndDrag(Cell c)
        {
            dragging = false;
            over.Children.Clear(); over.Visibility = Visibility.Collapsed; ghost = null;
            Swell(dropOn, false);
            Cell target = dropOn; dropOn = null;
            if (target != null) Merge(c.App, target);
        }

        // One app dropped on another makes a folder of the two; on a folder (yours or the names') it joins
        void Merge(AppEntry app, Cell target)
        {
            Folder f = target.Folder;
            if (f == null)
            {
                string a = app.Name.Split(' ')[0], b = target.App.Name.Split(' ')[0];
                f = new Folder { Name = a.Length >= 3 && string.Equals(a, b, StringComparison.OrdinalIgnoreCase) ? a : "Folder", Apps = new List<AppEntry> { target.App } };
            }
            if (f.Slot == 0) f.Slot = FreeSlot(); // (the names' folder you add to becomes yours)
            if (f.Slot == 0) return;              // (24 folders: enough)
            if (!f.Apps.Contains(app)) f.Apps.Add(app);
            Settings.Set("apps_folder_" + f.Slot, f.Name.Replace("|", "") + "|" + string.Join("|", f.Apps.Select(x => x.Id)));
            Rebuild();
        }

        void Rebuild()
        {
            Build();
            Relayout(false);
        }

        void AppMenuFor(AppEntry app, FrameworkElement anchor, Folder inFolder)
        {
            int ask = ++menuAsk; // (a slow answer for another tile, or a double click, must not open its menu over this one)
            // (a Store app's menu needs Windows' verb list: asked on a background thread, the menu opens when it is in)
            AppMenu.WhenReady(app, () =>
            {
                if (ask != menuAsk || !IsVisible || hiding || !anchor.IsLoaded) return;
                Point p = anchor.PointToScreen(new Point(anchor.ActualWidth / 2, anchor.ActualHeight - 10));
                List<GlassMenu.Row> rows = AppMenu.For(new Hit { App = app }, HideAnimated);
                if (inFolder != null && inFolder.Slot > 0)
                    rows.Add(new GlassMenu.Row("Remove from folder", () =>
                    {
                        inFolder.Apps.Remove(app);
                        Settings.Set("apps_folder_" + inFolder.Slot, inFolder.Apps.Count < 2 ? "" : inFolder.Name + "|" + string.Join("|", inFolder.Apps.Select(x => x.Id)));
                        CloseFolder(true); Rebuild();
                    }));
                rows.Add(new GlassMenu.Row("Hide from Apps", () => { Hidden.Add(app.Id); Settings.Set("apps_hidden", string.Join("|", Hidden)); CloseFolder(true); Rebuild(); }));
                GlassMenu.Show(rows, new Point(p.X / Dpi, p.Y / Dpi), false);
            });
        }

        // ---------------------------------------------------------------- a folder, open in place

        bool folderOpen; Border folderPanel; Border folderBack;

        void OpenFolder(Cell c)
        {
            if (folderOpen) return;
            folderOpen = true;
            folderBack = new Border { Width = Width, Height = Height, Background = new SolidColorBrush(Color.FromArgb(60, 0, 0, 0)) };
            folderBack.MouseLeftButtonUp += (s, e) => { e.Handled = true; CloseFolder(false); };
            var panel = new StackPanel();
            panel.Children.Add(new TextBlock { Text = c.Folder.Name, FontFamily = Theme.Display, FontSize = 17, Foreground = Theme.Primary, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 4, 0, 14) });
            var wrap = new WrapPanel { Width = Math.Min(4, c.Folder.Apps.Count) * 120 };
            foreach (AppEntry a in c.Folder.Apps)
            {
                AppEntry app = a;
                var t = new Grid { Width = 120, Height = 108, Background = Brushes.Transparent };
                var im = new Image { Width = 56, Height = 56, Margin = new Thickness(0, 6, 0, 0), VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
                RenderOptions.SetBitmapScalingMode(im, BitmapScalingMode.HighQuality);
                IconWorker.Get(app.Parsing, IconPx, src => im.Source = src);
                t.Children.Add(im);
                var name = Label(app.Name); name.Margin = new Thickness(6, 72, 6, 0);
                t.Children.Add(name);
                t.MouseLeftButtonUp += (s, e) => { e.Handled = true; Launch(app); };
                t.MouseRightButtonUp += (s, e) => { e.Handled = true; AppMenuFor(app, t, c.Folder); };
                wrap.Children.Add(t);
            }
            panel.Children.Add(wrap);
            bool light = Theme.Light;
            folderPanel = new Border
            {
                CornerRadius = new CornerRadius(26), Padding = new Thickness(22, 18, 22, 20), BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), Child = panel,
                Background = new SolidColorBrush(light ? Color.FromArgb(0xE6, 0xF4, 0xF4, 0xF7) : Color.FromArgb(0xD8, 0x2C, 0x2C, 0x30))
            };
            folderPanel.MouseLeftButtonUp += (s, e) => e.Handled = true;
            folderPanel.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Size sz = folderPanel.DesiredSize;
            double x = (Width - sz.Width) / 2, y = Math.Max(60, (Height - sz.Height) / 2 - 20);
            Canvas.SetLeft(folderPanel, x); Canvas.SetTop(folderPanel, y);
            Point from = c.Tile.TranslatePoint(new Point(TileW / 2, 48), Root);
            folderPanel.RenderTransformOrigin = new Point((from.X - x) / sz.Width, (from.Y - y) / sz.Height);
            var sc = new ScaleTransform(1, 1);
            folderPanel.RenderTransform = sc;
            over.Children.Add(folderBack); over.Children.Add(folderPanel);
            over.Visibility = Visibility.Visible;
            if (Motion.On("apps_open"))
            {
                int ms = Motion.Ms("apps_open", 260);
                var grow = Motion.Held(0.35, 1, 0, ms, Motion.EmphasizedDecelerate);
                sc.BeginAnimation(ScaleTransform.ScaleXProperty, grow); sc.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
                folderPanel.BeginAnimation(OpacityProperty, Motion.Held(0, 1, 0, ms * 3 / 4, Motion.Decelerate));
                folderBack.BeginAnimation(OpacityProperty, Motion.Held(0, 1, 0, ms, Motion.Decelerate));
            }
        }

        void CloseFolder(bool now)
        {
            if (!folderOpen) return;
            folderOpen = false;
            Border panel = folderPanel, back = folderBack;
            Action done = () => { if (!folderOpen) { over.Children.Clear(); over.Visibility = Visibility.Collapsed; } };
            if (now || !Motion.On("apps_open") || !IsVisible) { done(); return; }
            var sc = (ScaleTransform)panel.RenderTransform;
            var shrink = new DoubleAnimation(1, 0.6, TimeSpan.FromMilliseconds(Motion.Ms("apps_open", 150))) { EasingFunction = Motion.Standard };
            shrink.Completed += (s, e) => done();
            sc.BeginAnimation(ScaleTransform.ScaleXProperty, shrink); sc.BeginAnimation(ScaleTransform.ScaleYProperty, shrink);
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(Motion.Ms("apps_open", 150)));
            panel.BeginAnimation(OpacityProperty, fade); back.BeginAnimation(OpacityProperty, fade);
        }

        // ---------------------------------------------------------------- sorting the apps out

        static readonly Regex OfficeName = new Regex(@"^(Microsoft )?(Word|Excel|PowerPoint|Outlook( \((classic|new)\))?|OneNote|Access|Publisher|Visio|Project)$|^(LibreOffice|OpenOffice|WPS)\b", RegexOptions.IgnoreCase);
        static readonly HashSet<string> NotAGroup = new HashSet<string>(new[] { "microsoft", "windows", "google", "visual", "my", "the", "app", "new" }, StringComparer.OrdinalIgnoreCase);

        static bool IsGame(AppEntry a)
        {
            foreach (Game g in GameLib.All)
            {
                if (string.Equals(g.Name, a.Name, StringComparison.OrdinalIgnoreCase)) return true;
                if (a.Exe != null && !string.IsNullOrEmpty(g.Folder) && a.Exe.StartsWith(g.Folder.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)) return true;
            }
            return false;
        }

        // The Office apps together, and any name shared by three or more apps ("Adobe ...", "JetBrains ...")
        static List<Folder> AutoFolders(List<AppEntry> pool)
        {
            var res = new List<Folder>();
            var office = pool.Where(a => OfficeName.IsMatch(a.Name)).ToList();
            if (office.Count >= 2) res.Add(new Folder { Name = "Office", Apps = office });
            foreach (var g in pool.Except(office).GroupBy(a => a.Name.Split(' ')[0].Trim(), StringComparer.OrdinalIgnoreCase))
                if (g.Key.Length >= 3 && !NotAGroup.Contains(g.Key) && g.Count() >= 3) res.Add(new Folder { Name = g.Key, Apps = g.ToList() });
            return res;
        }

        static List<Folder> UserFolders(Dictionary<string, AppEntry> byApp)
        {
            var list = new List<Folder>();
            for (int n = 1; n <= 24; n++)
            {
                string v = Settings.Get("apps_folder_" + n, "");
                if (v.Length == 0) continue;
                string[] p = v.Split('|');
                var f = new Folder { Name = p[0], Slot = n };
                for (int i = 1; i < p.Length; i++) { AppEntry a; if (byApp.TryGetValue(p[i], out a)) f.Apps.Add(a); }
                if (f.Apps.Count >= 2) list.Add(f);
            }
            return list;
        }

        static int FreeSlot()
        {
            for (int n = 1; n <= 24; n++) if (Settings.Get("apps_folder_" + n, "").Length == 0) return n;
            return 0;
        }

        // When each app was first seen here (as a day number; 0 = it was already there the first time this ran): a blue dot for 3 days
        static int Today { get { return (int)(DateTime.UtcNow - new DateTime(2024, 1, 1)).TotalDays; } }
        static string IdHash(string id)
        {
            uint h = 2166136261;
            foreach (char ch in id.ToLowerInvariant()) { h ^= ch; h *= 16777619; }
            return h.ToString("x8");
        }

        static Dictionary<string, int> FirstSeen(List<AppEntry> apps)
        {
            string stored = Settings.Get("apps_first", "");
            bool firstRun = stored.Length == 0;
            var d = new Dictionary<string, int>();
            foreach (string part in stored.Split('|'))
            {
                int i = part.IndexOf('*'); int day;
                if (i > 0 && int.TryParse(part.Substring(i + 1), out day)) d[part.Substring(0, i)] = day;
            }
            bool changed = false;
            foreach (AppEntry a in apps) { string k = IdHash(a.Id); if (!d.ContainsKey(k)) { d[k] = firstRun ? 0 : Today; changed = true; } }
            if (changed) Settings.Set("apps_first", string.Join("|", d.Select(kv => kv.Key + "*" + kv.Value)));
            return d;
        }

        // --shot self-check: the Office folder, a shared name makes a folder (but not "Microsoft"), the 3-day dot
        public static string Check()
        {
            Func<string, AppEntry> app = n => new AppEntry { Name = n, Id = n };
            var apps = new[] { "Word", "Excel", "Adobe Reader", "Adobe Photoshop", "Adobe Premiere", "Notepad", "Microsoft Edge", "Microsoft Store", "Microsoft Teams" }.Select(app).ToList();
            List<Folder> f = AutoFolders(apps);
            var seen = new Dictionary<string, int> { { IdHash("new"), Today - 2 }, { IdHash("old"), Today - 9 }, { IdHash("first"), 0 } };
            bool ok = f.Count == 2 && f[0].Name == "Office" && f[0].Apps.Count == 2 && f[1].Name == "Adobe" && f[1].Apps.Count == 3
                && IsNew(app("new"), seen) && !IsNew(app("old"), seen) && !IsNew(app("first"), seen) && !IsNew(app("never seen"), seen);
            string why = ok && App.Wpf != null ? Cycles() : null; // (only where the app is running: the bench without one skips it)
            return (ok && why == null ? "PASS" : "FAIL " + why) + " Apps grid check (Office and shared-name folders, new-app dot, ten openings reuse one window)";
        }

        // Ten openings and closings, far off screen: still the one window (no new one per opening, none left behind), the same tiles, and
        // nothing left open. null = fine, otherwise what went wrong. (Before the window was kept: a new one every opening, ~7 MB of memory each.)
        static string Cycles()
        {
            bool quiet = Quiet, used = GpuMemory.Used; Quiet = true;
            Launchpad w = null;
            int before = System.Windows.Application.Current.Windows.OfType<Launchpad>().Count(); // (all of them, the real one included)
            try
            {
                w = new Launchpad();
                int tiles = -1;
                for (int i = 0; i < 10; i++)
                {
                    w.Toggle();
                    if (!w.IsVisible || !Shown) return "opening " + i + " didn't show";
                    if (w.shrunk || w.Width != w.fullW || w.Height != w.fullH || w.Stale()) return "opening " + i + " didn't get its full size back";
                    string real = RealSize(w); if (real != null) return "opening " + i + ": " + real;
                    if (w.folderOpen || w.box.Text.Length > 0 || w.query.Length > 0 || w.typing.IsEnabled) return "opening " + i + " came back with the last one's folder or search";
                    if (tiles < 0) tiles = w.cells.Count; else if (w.cells.Count != tiles) return "the tiles were built again";
                    if (i % 3 == 1) // (left half done: a folder open, something typed)
                    {
                        Cell f = w.cells.FirstOrDefault(c => c.Folder != null);
                        if (f != null) w.OpenFolder(f);
                        w.box.Text = "zz";
                    }
                    w.HideAnimated();
                    if (w.IsVisible || Shown || !w.idle.IsEnabled || !w.shrink.IsEnabled) return "closing " + i + " didn't hide it";
                    if (i % 4 == 2) { w.Shrink(); if (!w.shrunk || w.Width != 1) return "it wasn't made 1x1"; } // (the next opening must give the full size back, and not take the shrunk window for a changed screen)
                }
                int n = System.Windows.Application.Current.Windows.OfType<Launchpad>().Count();
                return n == before + 1 ? null : "the window count went " + before + " -> " + n + " (one expected)";
            }
            catch (Exception e) { return e.GetType().Name; }
            finally
            {
                Quiet = quiet; GpuMemory.Used = used; Shown = false;
                if (w != null) { try { w.Close(); } catch { } }
            }
        }

        static bool IsNew(AppEntry a, Dictionary<string, int> seen)
        {
            int day;
            return seen.TryGetValue(IdHash(a.Id), out day) && day > 0 && Today - day <= 3;
        }
    }
}
