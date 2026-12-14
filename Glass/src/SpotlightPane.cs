// Spotlight (Alt+Space): search box, filter chips (Tab cycles them), grouped results with a Top hit, a preview pane with
// per-type actions, and instant answers (Answers.cs). Files come from Windows' own index (Search in Spotlight.cs).
// Recents keeps what you opened lately (ids and times only, in the settings file) for "opened 2 min ago".
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Glass
{
    // What you opened lately: app ids and file paths with the time (Usage.Bump calls Touch), newest first, the last 40
    public static class Recents
    {
        static List<KeyValuePair<string, long>> list;
        static readonly object gate = new object();

        static void Load()
        {
            list = new List<KeyValuePair<string, long>>();
            foreach (string part in Settings.Get("recent", "").Split('|'))
            {
                int i = part.LastIndexOf('*'); long t;
                if (i > 0 && long.TryParse(part.Substring(i + 1), out t)) list.Add(new KeyValuePair<string, long>(part.Substring(0, i), t));
            }
        }

        static long Now() { return (long)(DateTime.UtcNow - new DateTime(1970, 1, 1)).TotalSeconds; }

        public static void Touch(string id)
        {
            if (string.IsNullOrEmpty(id)) return;
            lock (gate)
            {
                if (list == null) Load();
                list.RemoveAll(k => string.Equals(k.Key, id, StringComparison.OrdinalIgnoreCase));
                list.Insert(0, new KeyValuePair<string, long>(id.Replace("|", ""), Now()));
                if (list.Count > 40) list.RemoveRange(40, list.Count - 40);
                Settings.Set("recent", string.Join("|", list.Select(k => k.Key + "*" + k.Value)));
            }
        }

        // newest first
        public static List<KeyValuePair<string, DateTime>> All()
        {
            lock (gate)
            {
                if (list == null) Load();
                return list.Select(k => new KeyValuePair<string, DateTime>(k.Key, new DateTime(1970, 1, 1).AddSeconds(k.Value).ToLocalTime())).ToList();
            }
        }

        public static DateTime? When(string id)
        {
            foreach (var k in All()) if (string.Equals(k.Key, id, StringComparison.OrdinalIgnoreCase)) return k.Value;
            return null;
        }

        public static string Age(DateTime when)
        {
            TimeSpan d = DateTime.Now - when;
            if (d < TimeSpan.Zero) d = TimeSpan.Zero;
            if (d.TotalMinutes < 1) return "just now";
            if (d.TotalHours < 1) return (int)d.TotalMinutes + " min ago";
            if (d.TotalDays < 1) return (int)d.TotalHours + " h ago";
            if (d.TotalDays < 2) return "yesterday";
            if (d.TotalDays < 30) return (int)d.TotalDays + " days ago";
            if (d.TotalDays < 365) return (int)(d.TotalDays / 30) + " mo ago";
            return (int)(d.TotalDays / 365) + " y ago";
        }
    }

    public class Spotlight : GlassWindow
    {
        class Act { public string Text, Keys; public Action Run; }
        // What the preview needs from the disk or Windows: loaded off the UI thread, 90 ms after the selection stops moving
        class Detail { public long Len; public string Text, Names; public int Windows; public List<AppWindow> Wins; public BitmapImage Thumb; }

        const double GlassW = 860, HiBase = 60;
        static readonly string[] Chips = { "All", "Apps", "Files", "Folders", "Settings", "Web" };
        static readonly string[] Groups = { "Apps", "Files", "Settings", "More" };
        static readonly FontFamily Glyphs = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
        static readonly Brush TopFill = Frozen(new SolidColorBrush(Color.FromArgb(46, 10, 132, 255))), Amber = Frozen(new SolidColorBrush(Color.FromRgb(255, 179, 64)));
        static readonly HashSet<string> TextExt = new HashSet<string>(("txt md cs js ts json xml html htm css py cpp c h java log csv ini yaml yml bat ps1 sh sql toml cfg rs go cmd").Split(' ')),
                                        ImageExt = new HashSet<string>("png jpg jpeg gif bmp tif tiff ico".Split(' '));

        static Brush Frozen(SolidColorBrush b) { b.Freeze(); return b; }

        readonly TextBox box = new TextBox();
        readonly StackPanel col = new StackPanel();
        readonly Grid body = new Grid { Height = 410 }, chipHost = new Grid { Margin = new Thickness(18, 0, 18, 8) }, listHost = new Grid();
        readonly StackPanel results = new StackPanel { Margin = new Thickness(6, 2, 6, 6) };
        readonly Border pane = new Border { Width = 250, ClipToBounds = true, Padding = new Thickness(14, 12, 14, 12), BorderBrush = Theme.Faint, BorderThickness = new Thickness(1, 0, 0, 0) };
        readonly Border hilite = new Border { Height = HiBase, CornerRadius = new CornerRadius(8), Background = Theme.Selected, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(6, 0, 6, 0), IsHitTestVisible = false, Opacity = 0, RenderTransformOrigin = new Point(0, 0) };
        readonly Border pill = new Border { Width = 100, Height = 22, CornerRadius = new CornerRadius(11), Background = Theme.Selected, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center, IsHitTestVisible = false, Opacity = 0, RenderTransformOrigin = new Point(0, 0.5) };
        readonly ScaleTransform hiScale = new ScaleTransform(1, 1), pillScale = new ScaleTransform(1, 1);
        readonly TranslateTransform hiMove = new TranslateTransform(), pillMove = new TranslateTransform();
        readonly RectangleGeometry shapeClip = new RectangleGeometry();
        readonly List<Border> chipBoxes = new List<Border>();
        readonly DispatcherTimer typing = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(110) }, paneTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(90) };
        readonly HashSet<string> adminAsked = new HashSet<string>();
        List<Hit> raw = new List<Hit>();    // everything found for the box, before the chip's filter
        List<Hit> hits = new List<Hit>();   // what is listed, in order
        readonly List<Border> rows = new List<Border>(); // one per hit
        List<string> childKeys = new List<string>();      // one per child of results: what it shows, so a rebuild animates only what is new
        HashSet<string> prevKeys = new HashSet<string>();
        double[] chipX, chipW;
        double headerH = 98, fullH = 520, shown = 520; // the glass: the search + chips part, all of it, and what is shown now
        List<AppWindow> wins; // the open windows, asked once per opening (for "3 windows")
        Hit paneFor;
        bool warmed;
        Detail detail;
        int selected, searchId, chip, shapeRun;
        bool hiding, browsing, noFilter, pending, chipChanged; // browsing: arrowed into the results (Space previews instead of typing); noFilter: clipboard history ignores the chips; pending: files are being looked for

        public Spotlight()
        {
            MotionArea = "spotlight";
            GpuSeeThrough = true; // the glass grows and shrinks with the results, as Control Center's does: drawn see-through by the GPU, no window resize per frame
            CustomShape = true;
            Topmost = true;
            GlassWidth = GlassW;
            Height = 650; // fixed, so typing never resizes (and re-captures) the window; the glass shape inside it grows and shrinks (GrowTo)
            Radius = 24;
            Milk = -0.12;
            Soften = 8;
            shapeClip.RadiusX = shapeClip.RadiusY = Radius;
            Root.Clip = shapeClip;
            var row = new DockPanel { Margin = new Thickness(18, 12, 18, 6) };
            var glyph = new TextBlock { Text = "", FontFamily = Glyphs, FontSize = 20, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 2, 12, 0) };
            DockPanel.SetDock(glyph, System.Windows.Controls.Dock.Left);
            row.Children.Add(glyph);
            box.FontFamily = Theme.Display;
            box.FontSize = 24;
            box.Foreground = Theme.Primary;
            box.CaretBrush = Theme.Primary;
            box.Background = Brushes.Transparent;
            box.BorderThickness = new Thickness(0);
            box.SelectionBrush = Theme.Accent;
            box.FocusVisualStyle = null;
            var hint = new TextBlock { Text = "Spotlight Search", FontFamily = Theme.Display, FontSize = 24, Foreground = Theme.Faint, IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 0, 0) };
            var stack = new Grid();
            stack.Children.Add(hint);
            stack.Children.Add(box);
            row.Children.Add(stack);
            col.Children.Add(row);

            // the chips: one pill slides under the chosen one (a translate and a scale: no layout)
            pill.RenderTransform = new TransformGroup { Children = { pillScale, pillMove } };
            chipHost.Children.Add(pill);
            var chipRow = new StackPanel { Orientation = Orientation.Horizontal };
            for (int i = 0; i < Chips.Length; i++)
            {
                int index = i;
                var c = new Border { CornerRadius = new CornerRadius(11), Padding = new Thickness(11, 2, 11, 3), Margin = new Thickness(0, 0, 6, 0), Cursor = Cursors.Hand, Background = Brushes.Transparent,
                                     Child = new TextBlock { Text = Chips[i], FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Secondary } };
                c.MouseLeftButtonUp += (s, e) => { SetChip(index); e.Handled = true; };
                chipBoxes.Add(c);
                chipRow.Children.Add(c);
            }
            chipHost.Children.Add(chipRow);
            col.Children.Add(chipHost);
            col.Children.Add(new Border { Height = 1, Background = Theme.Faint, Margin = new Thickness(14, 0, 14, 0) });

            body.ColumnDefinitions.Add(new ColumnDefinition());
            body.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            hilite.RenderTransform = new TransformGroup { Children = { hiScale, hiMove } }; // the selection slides from row to row (a translate and a scale)
            listHost.Children.Add(hilite);
            listHost.Children.Add(results);
            body.Children.Add(new ScrollViewer { VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, Content = listHost });
            Grid.SetColumn(pane, 1);
            body.Children.Add(pane);
            col.Children.Add(body);

            col.Children.Add(new Border { Height = 1, Background = Theme.Faint, Margin = new Thickness(14, 0, 14, 0) });
            col.Children.Add(new TextBlock { Text = "↑↓ move   ·   Tab filter   ·   Enter open   ·   Ctrl+Enter location   ·   =25*4 for maths", FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Faint, Margin = new Thickness(18, 7, 18, 8) });
            Root.Children.Add(col);

            box.TextChanged += (s, e) =>
            {
                browsing = false;
                hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Hidden;
                typing.Stop();
                if (box.Text.Length == 0) Run(""); else typing.Start(); // (an empty box shrinks back to the search bar at once)
            };
            typing.Tick += (s, e) => { typing.Stop(); Run(box.Text); };
            paneTimer.Tick += (s, e) => { paneTimer.Stop(); if (paneFor != null) LoadDetail(paneFor); };
            Loaded += (s, e) => Measured();
            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => AppMenu.OnDeactivated(this, HideAnimated, () => hiding);
        }

        // Once laid out: how tall the glass is, with and without the results, and where each chip sits (for the pill)
        void Measured()
        {
            col.UpdateLayout();
            fullH = col.ActualHeight;
            headerH = VisualTreeHelper.GetOffset(body).Y;
            chipX = chipBoxes.Select(c => c.TranslatePoint(new Point(0, 0), chipHost).X).ToArray();
            chipW = chipBoxes.Select(c => c.ActualWidth).ToArray();
            pill.Height = chipBoxes[0].ActualHeight;
            MovePill(false);
            MoveHilite(false);
            PlaceShape(Want());
        }

        public void Toggle()
        {
            if (IsVisible && !hiding) { HideAnimated(); return; }
            hiding = false;
            Warm();
            long t = Perf.Now();
            Catalog.Freshen();
            Money.RefreshIfDue(); // the exchange rates, at most once a day, in the background
            wins = null;
            chip = 0; MovePill(false);
            bool had = box.Text.Length > 0;
            box.Text = ""; // (its TextChanged runs the empty search: only when the box was already empty, here)
            Perf.Span("Toggle: prepare", t); t = Perf.Now();
            if (!had) Run("");
            Perf.Span("Toggle: Run(empty)", t); t = Perf.Now();
            Left = (SystemParameters.PrimaryScreenWidth - Width) / 2;
            Top = SystemParameters.PrimaryScreenHeight * 0.2 - Shadow;
            Show();
            Perf.Span("Toggle: Show", t); t = Perf.Now();
            Native.TakeForeground(Handle);
            Activate();
            box.Focus();
            Keyboard.Focus(box);
            Perf.Span("Toggle: focus", t); t = Perf.Now();
            MoveHilite(false);
            Perf.Span("Toggle: MoveHilite", t); t = Perf.Now();
            SpringIn(0.95);
            Perf.Span("Toggle: SpringIn", t);
        }

        // Glass startup, one of the Later(...) jobs: the window and its handle are made, the answer code runs once, then the memory is trimmed, so the
        // first Alt+Space doesn't pay for them (measured: the first opening blocked the UI thread ~510 ms, ~190 ms of it the window being made)
        public void Prewarm()
        {
            if (Glass.Focus.GameHold() != null) return; // (a game is running: the first Alt+Space makes the window instead)
            new System.Windows.Interop.WindowInteropHelper(this).EnsureHandle();
            Warm();
            Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, new Action(Native.TrimMemory));
        }

        // The answer code's first run costs ~15 ms (JIT, regexes): once, on a pool thread, not at the first keystroke
        void Warm()
        {
            if (warmed) return;
            warmed = true;
            ThreadPool.QueueUserWorkItem(_ => { Answers.Try("2+2"); Answers.Try("5 km to mi"); Answers.Try("time in tokyo"); Answers.Try("100 usd to pkr"); });
        }

        public void TypeForShot(string s) { box.Text = s; }
        public void PerfChip(int i) { SetChip(i); }
        public void PerfMove(int d) { if (hits.Count > 0) Select((selected + d + hits.Count) % hits.Count, true, true); }

        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            QuickLook.Dismiss();
            hiding = true;
            SpringOut(0.97, () => { Hide(); hiding = false; Native.TrimMemory(); });
        }

        void SetChip(int i)
        {
            chip = (i + Chips.Length) % Chips.Length;
            chipChanged = true;
            MovePill(true);
            typing.Stop();
            Run(box.Text);
            box.Focus();
        }

        void MovePill(bool animate)
        {
            for (int i = 0; i < chipBoxes.Count; i++) ((TextBlock)chipBoxes[i].Child).Foreground = i == chip ? Theme.Primary : Theme.Secondary;
            if (chipX == null) return;
            double x = chipX[chip], sx = chipW[chip] / 100.0;
            pill.Opacity = 1;
            if (!animate || !Motion.On("spotlight"))
            {
                pillMove.BeginAnimation(TranslateTransform.XProperty, null); pillScale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                pillMove.X = x; pillScale.ScaleX = sx;
                return;
            }
            var d = TimeSpan.FromMilliseconds(Motion.Ms("spotlight", 220));
            pillMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(x, d) { EasingFunction = Motion.EmphasizedDecelerate });
            pillScale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(sx, d) { EasingFunction = Motion.EmphasizedDecelerate });
        }

        // The selection: one highlight sliding to the chosen row, height included (Translate + Scale, as the pill)
        void MoveHilite(bool animate)
        {
            if (!IsLoaded) return;
            if (selected >= rows.Count) { hilite.Opacity = 0; return; }
            long t0 = Perf.Now();
            results.UpdateLayout();
            Perf.Span("MoveHilite UpdateLayout", t0);
            Border r = rows[selected];
            double y = results.Margin.Top + VisualTreeHelper.GetOffset(r).Y, sy = Math.Max(1, r.ActualHeight) / HiBase;
            hilite.Opacity = 1;
            if (!animate || !Motion.On("spotlight"))
            {
                hiMove.BeginAnimation(TranslateTransform.YProperty, null); hiScale.BeginAnimation(ScaleTransform.ScaleYProperty, null);
                hiMove.Y = y; hiScale.ScaleY = sy;
                return;
            }
            var d = TimeSpan.FromMilliseconds(Motion.Ms("spotlight", 150));
            hiMove.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(y, d) { EasingFunction = Motion.Decelerate });
            hiScale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(sy, d) { EasingFunction = Motion.Decelerate });
        }

        // ---------------------------------------------------------------- the glass grows and shrinks with the results

        // The window is always its full size; only the glass shape (and a clip on the content) follows the height, frame by frame,
        // as Control Center's does (a shader value, a clip and the window region: no layout, no window resize, no new glass picture)
        double Want() { return hits.Count > 0 ? fullH : pending ? shown : box.Text.Length == 0 ? headerH : headerH + 46; }

        // cut: the window's shape follows too (a new window region every frame made Windows redraw the window's frame each time:
        // a grow cuts once to the space it moves through, then only at its end, as the Now Bar's morph does)
        void PlaceShape(double h, bool cut = true)
        {
            shown = h;
            shapeClip.Rect = new Rect(0, 0, GlassW, h);
            if (IsLoaded) PlaceGlassAt(new Rect(0, 0, GlassW, h), Radius, cut);
        }

        void GrowTo(double h)
        {
            int run = ++shapeRun;
            double from = shown;
            if (!IsLoaded || !IsVisible || hiding || Math.Abs(h - from) < 0.5 || !Motion.On("spotlight")) { PlaceShape(h); return; }
            CutTo(new Rect(0, 0, GlassW, Math.Max(from, h))); // (the window's shape: once for the whole grow)
            int ms = Motion.Ms("spotlight", 420);
            var ease = Motion.Smooth(ms);
            Stopwatch clock = null;
            EventHandler tick = null;
            tick = (s, e) =>
            {
                if (run != shapeRun || !IsVisible) { CompositionTarget.Rendering -= tick; return; }
                if (clock == null) clock = Stopwatch.StartNew();
                double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms);
                long t0 = Perf.Now();
                PlaceShape(from + (h - from) * ease.Progress(t), t >= 1);
                Perf.Span("glass step (PlaceShape)", t0);
                if (t >= 1) CompositionTarget.Rendering -= tick;
            };
            CompositionTarget.Rendering += tick;
        }


        // ---------------------------------------------------------------- keys

        static string Where(Hit h) { return h.File ?? (h.App != null ? h.App.Exe : null); }

        void OnKey(object s, KeyEventArgs e)
        {
            ModifierKeys mods = Keyboard.Modifiers;
            bool ctrl = (mods & ModifierKeys.Control) != 0, shift = (mods & ModifierKeys.Shift) != 0;
            if (e.Key == Key.Escape) { HideAnimated(); e.Handled = true; }
            else if (e.Key == Key.P && ctrl && shift && hits.Count > 0 && !typing.IsEnabled)
            {
                ToggleFavorite(hits[selected]);
                e.Handled = true;
            }
            else if (e.Key == Key.Tab) { SetChip(chip + (shift ? -1 : 1)); e.Handled = true; }
            else if (e.Key == Key.Down && hits.Count > 0) { browsing = true; Select((selected + 1) % hits.Count, true, true); e.Handled = true; }
            else if (e.Key == Key.Up && hits.Count > 0) { browsing = true; Select((selected - 1 + hits.Count) % hits.Count, true, true); e.Handled = true; }
            else if (e.Key == Key.Space && (browsing || shift) && hits.Count > 0 && hits[selected].File != null)
            {
                // Quick Look: Space on a result previews it, like Finder; the arrows then move through the results' files
                QuickLook.Toggle(hits[selected].File, hits.Where(x => x.File != null).Select(x => x.File).ToList(), null);
                e.Handled = true;
            }
            else if (e.Key == Key.Enter && (hits.Count > 0 || typing.IsEnabled)) // (typed fast: no search has run yet)
            {
                // Results from a search still running don't count: run the latest query first
                if (typing.IsEnabled) { typing.Stop(); Run(box.Text); }
                e.Handled = true;
                if (hits.Count == 0) return; // the latest text found nothing
                Hit h = hits[Math.Min(selected, hits.Count - 1)];
                if (ctrl && shift && h.App != null) { HideAnimated(); AppMenu.RunAsAdmin(h.App); }
                else if (ctrl) { if (Where(h) != null) { HideAnimated(); Search.Reveal(new Hit { File = Where(h) }); } }
                else { HideAnimated(); Search.Open(h); }
            }
        }

        // ---------------------------------------------------------------- finding

        Hit AnswerHit(string q)
        {
            Answer a = Answers.Try(q);
            if (a != null)
            {
                string text = a.Big;
                return new Hit { Kind = "answer", Name = "= " + a.Big, Detail = a.Sub, Ans = a, Score = 1000, Run = () => { try { Clipboard.SetText(text); } catch { } } };
            }
            return Actions.Answer(q) ?? Actions.OnlineAnswer(q, false) ?? Actions.UrlHit(q);
        }

        void Run(string q)
        {
            long t0 = Perf.Now();
            try { Run2(q); } finally { Perf.Span("Run (all, incl. Rebuild)", t0); }
        }

        void Run2(string q)
        {
            q = q.Trim();
            int id = ++searchId;
            noFilter = false;
            pending = false;
            if (q.Length == 0) { Set(FavoriteHits()); return; }
            if (Actions.WantsClipboard(q))
            {
                Set(new List<Hit>());
                string filter = System.Text.RegularExpressions.Regex.Replace(q, @"^(clip|clipboard|paste)\b\s*", "", System.Text.RegularExpressions.RegexOptions.IgnoreCase); // "clip invoice": only items with "invoice"
                Actions.ClipHistory(filter, list => { if (id == searchId && IsVisible) { noFilter = true; Set(list); } });
                return;
            }
            // The answer (maths, units, a city's time, currency, a timer, a definition, a web address) first, then apps, commands, Settings pages
            // and games by how well they match, then files and folders, then "Search the web" and FRIDAY
            long ta = Perf.Now();
            Hit answer = AnswerHit(q);
            Perf.Span("Run: AnswerHit", ta); ta = Perf.Now();
            var found = new List<Hit>();
            if (answer != null) found.Add(answer);
            found.AddRange(Search.Apps(q, 6).Concat(Actions.Matches(q)).OrderByDescending(h => h.Score).ThenBy(h => h.Name.Length).Take(10));
            Perf.Span("Run: apps + commands", ta);
            var tail = new List<Hit>();
            if (Settings.On("spotlight_web", true)) tail.Add(Actions.WebHit(q));
            if (Friday.On && Settings.On("spotlight_friday", true)) tail.Add(FridayHit(q));
            bool files = q.Length >= 2 && answer == null && (chip == 0 || chip == 2 || chip == 3); // files or an online answer follow
            pending = files;
            Set(files ? found : found.Concat(tail).ToList()); // (the web row waits for them: a quick Enter on it sent a file name to Google)
            if (!files) return;
            bool online = Actions.WantsOnline(q); // "define ...": ask the web instead of the index
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Hit net = null;
                var list = new List<Hit>();
                Thread.Sleep(online ? 250 : 120); // only what you stopped typing goes to the network / the index (a dropped index query kept running)
                if (id != searchId) return;
                if (online) net = Actions.OnlineAnswer(q, true);
                else
                {
                    int max = chip == 0 ? 6 : 14;
                    var find = Task.Factory.StartNew(() => Search.Files(q, max));
                    if (find.Wait(1000)) list = find.Result; // a slow index mustn't leave old results up
                }
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (id != searchId || !IsVisible) return;
                    pending = false;
                    var all = new List<Hit>();
                    if (net != null) all.Add(net);
                    all.AddRange(found); all.AddRange(list); all.AddRange(tail);
                    Set(all);
                }));
            });
        }

        static Hit FridayHit(string q)
        {
            string text = q;
            return new Hit { Kind = "friday", Name = "Ask " + Friday.Name + " about “" + (q.Length > 40 ? q.Substring(0, 40) + "…" : q) + "”", Glyph = "", Run = () => Friday.Ask(text) };
        }

        static void Classify(Hit h)
        {
            if (h.Kind != null) return;
            h.Kind = h.Ans != null ? "answer" : h.App != null ? "app" : h.File != null ? (Directory.Exists(h.File) ? "folder" : "file")
                   : h.Detail == "Settings" ? "setting" : h.Detail == "Game" ? "game" : h.Detail == "Command" ? "cmd" : h.Detail == "Website" || h.Detail == "Google" ? "web" : "other";
        }

        bool Passes(Hit h)
        {
            string k = h.Kind;
            switch (chip)
            {
                case 1: return k == "app" || k == "game" || k == "cmd";
                case 2: return k == "file";
                case 3: return k == "folder";
                case 4: return k == "setting";
                case 5: return k == "web" || k == "friday";
                default: return true;
            }
        }

        static string GroupOf(Hit h)
        {
            string k = h.Kind;
            return k == "app" || k == "game" || k == "cmd" ? Groups[0] : k == "file" || k == "folder" ? Groups[1] : k == "setting" ? Groups[2] : Groups[3];
        }

        void Set(List<Hit> list) { raw = list; Rebuild(); }

        static List<string> FavoriteKeys()
        {
            return Settings.Get("spotlight_favorites", "").Split(';').Where(x => x.Length > 0).Take(3).ToList();
        }

        static string FavoriteKey(Hit hit)
        {
            if (hit.App != null) return "app:" + hit.App.Id;
            return hit.Detail == "Command" ? "cmd:" + hit.Name : null;
        }

        static string EncodeFavorite(string key) { return Uri.EscapeDataString(key); }

        static List<Hit> FavoriteHits()
        {
            var hits = new List<Hit>();
            foreach (string saved in FavoriteKeys())
            {
                string key = Uri.UnescapeDataString(saved);
                if (key.StartsWith("app:", StringComparison.Ordinal))
                {
                    var app = Catalog.Apps.FirstOrDefault(a => "app:" + a.Id == key);
                    if (app != null) hits.Add(new Hit { Name = app.Name, Detail = "App", App = app, Icon = app.Parsing });
                }
                else if (key.StartsWith("cmd:", StringComparison.Ordinal))
                {
                    var hit = Actions.Matches(key.Substring(4)).FirstOrDefault(h => FavoriteKey(h) == key);
                    if (hit != null) hits.Add(hit);
                }
            }
            return hits;
        }

        void ToggleFavorite(Hit hit)
        {
            string id = FavoriteKey(hit);
            if (id == null) return;
            string key = EncodeFavorite(id);
            var keys = FavoriteKeys();
            if (!keys.Remove(key))
            {
                keys.Insert(0, key);
                if (keys.Count > 3) keys.RemoveAt(3);
            }
            Settings.Set("spotlight_favorites", string.Join(";", keys));
            if (box.Text.Length == 0) Run("");
            else BuildPane(hit, detail, false);
        }

        // The list on screen: the Top hit, then the rest under Apps / Files / Settings / More (nothing while the box is empty: the glass is just the search bar).
        // Built once at its final layout; what is new fades and rises in (all of it, staggered, when the chip changed or the list was empty);
        // the glass then grows or shrinks to fit (GrowTo)
        void Rebuild()
        {
            long t0 = Perf.Now(), t1;
            foreach (Hit h in raw) Classify(h);
            List<Hit> list = noFilter ? raw.ToList() : raw.Where(Passes).ToList();
            bool all = chipChanged || hits.Count == 0;
            chipChanged = false;
            hits = new List<Hit>();
            rows.Clear();
            results.Children.Clear();
            childKeys = new List<string>();
            bool favorites = box.Text.Length == 0;
            if (favorites && list.Count > 0)
            {
                Header("Favorites");
                foreach (Hit hit in list) AddRow(hit, false);
            }
            else if (chip == 0 && !noFilter && list.Count > 0)
            {
                Header("Top hit");
                AddRow(list[0], true);
                list.RemoveAt(0);
            }
            foreach (string g in favorites ? new string[0] : noFilter ? new[] { "" } : Groups)
            {
                List<Hit> members = noFilter ? list : list.Where(h => GroupOf(h) == g).ToList();
                if (members.Count == 0) continue;
                if (g.Length > 0) Header(g);
                foreach (Hit h in members) AddRow(h, false);
            }
            if (hits.Count == 0 && !pending && box.Text.Length > 0)
            {
                results.Children.Add(new TextBlock { Text = "Nothing found", FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Faint, Margin = new Thickness(14, 16, 0, 0) });
                childKeys.Add("empty");
            }
            selected = 0;
            Perf.Span("rebuild: rows", t0); t1 = Perf.Now();
            Appear(all);
            Perf.Span("rebuild: Appear", t1); t1 = Perf.Now();
            MoveHilite(false);
            Perf.Span("rebuild: MoveHilite", t1); t1 = Perf.Now();
            SelectPane();
            Perf.Span("rebuild: SelectPane", t1); t1 = Perf.Now();
            GrowTo(Want());
            Perf.Span("rebuild: GrowTo", t1);
            Perf.Span("rebuild: total", t0);
        }

        void Header(string text)
        {
            results.Children.Add(new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Theme.Secondary, Margin = new Thickness(10, 8, 0, 3) });
            childKeys.Add("h:" + text);
        }

        // Fade + rise (a translate: no layout) of what is new since the last list; nothing while the window is still closed (it animates itself)
        void Appear(bool all)
        {
            var keys = new HashSet<string>(childKeys);
            if (IsVisible && !hiding && Motion.On("spotlight"))
            {
                int k = 0;
                for (int i = 0; i < results.Children.Count; i++)
                {
                    if (!all && prevKeys.Contains(childKeys[i])) continue;
                    Rise(results.Children[i], all ? 10 : 4, Motion.Ms("spotlight", all ? 240 : 140), all ? Math.Min(k, 12) * 22 : 0);
                    k++;
                }
            }
            prevKeys = keys;
        }

        static void Rise(UIElement e, double dy, int ms, int wait)
        {
            var move = new TranslateTransform();
            e.RenderTransform = move;
            move.BeginAnimation(TranslateTransform.YProperty, Motion.Held(dy, 0, wait, ms, Motion.EmphasizedDecelerate));
            e.BeginAnimation(UIElement.OpacityProperty, Motion.Held(0, 1, wait, ms, Motion.EmphasizedDecelerate));
        }

        void AddRow(Hit h, bool top)
        {
            int index = hits.Count;
            var b = new Border { CornerRadius = new CornerRadius(8), Padding = top ? new Thickness(12, 9, 14, 9) : new Thickness(10, 5, 12, 5), Background = top ? TopFill : Brushes.Transparent };
            if (h.Ans != null) b.Child = AnswerCard(h.Ans);
            else
            {
                double px = top ? 38 : 28;
                var dp = new DockPanel();
                // the glyph shows until the icon is loaded (off the UI thread, IconWorker), then the icon replaces it
                var gl = new TextBlock { Text = h.Glyph ?? Glyph(h), FontFamily = Glyphs, FontSize = top ? 26 : 20, Foreground = Theme.Secondary, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                var img = new Grid { Width = px, Height = px, Margin = new Thickness(0, 0, 12, 0) };
                img.Children.Add(gl);
                if (!string.IsNullOrEmpty(h.Icon))
                {
                    var im = new Image { Width = px, Height = px };
                    RenderOptions.SetBitmapScalingMode(im, BitmapScalingMode.HighQuality);
                    img.Children.Add(im);
                    IconWorker.Get(h.Icon, 64, src => { if (src != null) { im.Source = src; gl.Visibility = Visibility.Collapsed; } });
                }
                DockPanel.SetDock(img, System.Windows.Controls.Dock.Left);
                dp.Children.Add(img);
                string right = h.Kind == "app" || h.Kind == "setting" || h.Kind == "web" ? null : h.Detail; // (an app's "App" and a Settings page's "Settings" say nothing the group doesn't)
                if (!string.IsNullOrEmpty(right) && !top)
                {
                    var detailText = new TextBlock { Text = right, FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 140 };
                    DockPanel.SetDock(detailText, System.Windows.Controls.Dock.Right);
                    dp.Children.Add(detailText);
                }
                var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                names.Children.Add(new TextBlock { Text = h.Name, FontFamily = top ? Theme.Display : Theme.Text, FontSize = top ? 18 : 15, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis });
                if (top && !string.IsNullOrEmpty(h.Detail))
                    names.Children.Add(new TextBlock { Text = h.Detail, FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 1, 0, 0) });
                dp.Children.Add(names);
                b.Child = dp;
            }
            b.MouseEnter += (s, e) => Select(index, false, true);
            b.MouseLeftButtonUp += (s, e) => { HideAnimated(); Search.Open(h); };
            b.MouseRightButtonUp += (s, e) =>
            {
                POINT p;
                Native.GetCursorPos(out p);
                double dpi = Dpi;
                GlassMenu.Show(AppMenu.For(h, HideAnimated), new Point(p.X / dpi, p.Y / dpi), false, true);
                e.Handled = true;
            };
            results.Children.Add(b);
            childKeys.Add(h.Kind + "|" + (h.File ?? (h.App != null ? h.App.Id : h.Name)));
            rows.Add(b);
            hits.Add(h);
        }

        static string Glyph(Hit h)
        {
            switch (h.Kind)
            {
                case "folder": return "";
                case "file": return "";
                case "setting": return "";
                case "web": return "";
                case "app": case "game": return "";
                default: return "";
            }
        }

        // The big answer: the result large, what was asked small, and (currency) where the rates are from; a click copies it
        static FrameworkElement AnswerCard(Answer a)
        {
            var sp = new StackPanel { Margin = new Thickness(6, 2, 6, 2) };
            sp.Children.Add(new TextBlock { Text = a.Big, FontFamily = Theme.Display, FontSize = 34, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis });
            sp.Children.Add(new TextBlock { Text = a.Sub, FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 1, 0, 0) });
            if (a.Note != null)
                sp.Children.Add(new TextBlock { Text = a.Note, FontFamily = Theme.Text, FontSize = 11.5, Foreground = a.Warn ? Amber : Theme.Faint, Margin = new Thickness(0, 4, 0, 0) });
            return sp;
        }

        // --shot: the right-click menu of the first result
        public void MenuForShot() { if (hits.Count > 0) GlassMenu.Show(AppMenu.For(hits[0], HideAnimated), new Point(Left + 260, Top + 140), false, true); }

        void Select(int n, bool scrollTo, bool animate)
        {
            selected = n;
            if (QuickLook.Open && n < hits.Count && hits[n].File != null) QuickLook.Go(hits[n].File); // (Quick Look follows the selection)
            if (scrollTo && n < rows.Count) rows[n].BringIntoView();
            MoveHilite(animate);
            SelectPane();
        }

        void SelectPane()
        {
            Hit h = selected < hits.Count ? hits[selected] : null;
            if (h == paneFor) return;
            paneFor = h;
            detail = null;
            BuildPane(h, null, true);
            paneTimer.Stop();
            if (h != null && (h.Kind == "app" || h.Kind == "file" || h.Kind == "folder")) paneTimer.Start(); // (the disk is asked once the selection rests)
        }

        // ---------------------------------------------------------------- the preview pane and its actions

        List<Act> Acts(Hit h, Detail d)
        {
            var l = new List<Act>();
            AppEntry a = h.App;
            switch (h.Kind)
            {
                case "app":
                    l.Add(new Act { Text = "Open", Keys = "Enter", Run = () => Search.Open(h) });
                    if (a.Aumid == null || AppMenu.AdminCached(a)) l.Add(new Act { Text = "Run as admin", Keys = "Ctrl+Shift+Enter", Run = () => AppMenu.RunAsAdmin(a) });
                    else if (d != null && adminAsked.Add(a.Id)) AppMenu.WhenReady(a, () => { if (paneFor == h) BuildPane(h, detail, false); }); // (a Store app: Windows says whether it has the verb)
                    if (a.Exe != null) l.Add(new Act { Text = "Open file location", Keys = "Ctrl+Enter", Run = () => Search.Reveal(new Hit { File = a.Exe }) });
                    if (d != null && d.Windows > 0) l.Add(new Act { Text = "New window", Run = () => Catalog.Launch(a) }); // (last: rows above never move when it appears; Start's entry, so a shortcut keeps its arguments, e.g. a Chrome profile)
                    break;
                case "file":
                    l.Add(new Act { Text = "Open", Keys = "Enter", Run = () => Search.Open(h) });
                    l.Add(new Act { Text = "Open with…", Run = () => Native.RunAsUser(Path.Combine(Environment.SystemDirectory, "rundll32.exe"), "shell32.dll,OpenAs_RunDLL " + Native.Quote(h.File)) });
                    l.Add(new Act { Text = "Copy path", Run = () => { try { Clipboard.SetText(h.File); } catch { } } });
                    l.Add(new Act { Text = "Copy file", Run = () => { try { var sc = new System.Collections.Specialized.StringCollection(); sc.Add(h.File); Clipboard.SetFileDropList(sc); } catch { } } });
                    l.Add(new Act { Text = "Show in folder", Keys = "Ctrl+Enter", Run = () => Search.Reveal(h) });
                    break;
                case "folder":
                    l.Add(new Act { Text = "Open", Keys = "Enter", Run = () => Search.Open(h) });
                    l.Add(new Act { Text = "Copy path", Run = () => { try { Clipboard.SetText(h.File); } catch { } } });
                    l.Add(new Act { Text = "Show in folder", Keys = "Ctrl+Enter", Run = () => Search.Reveal(h) });
                    break;
                case "answer": l.Add(new Act { Text = "Copy answer", Keys = "Enter", Run = () => Search.Open(h) }); break;
                case "friday": l.Add(new Act { Text = "Ask " + Friday.Name, Keys = "Enter", Run = () => Search.Open(h) }); break;
                case "game": l.Add(new Act { Text = "Play", Keys = "Enter", Run = () => Search.Open(h) }); break;
                default: l.Add(new Act { Text = "Open", Keys = "Enter", Run = () => Search.Open(h) }); break;
            }
            return l;
        }

        static string Size(long bytes)
        {
            if (bytes < 1024) return bytes + " B";
            if (bytes < 1 << 20) return (bytes >> 10) + " KB";
            if (bytes < 1 << 30) return (bytes / 1048576.0).ToString("0.#", CultureInfo.CurrentCulture) + " MB";
            return (bytes / 1073741824.0).ToString("0.#", CultureInfo.CurrentCulture) + " GB";
        }

        static string Peek(string path)
        {
            try
            {
                using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                {
                    var buf = new byte[2048];
                    int n = fs.Read(buf, 0, buf.Length);
                    if (n == 0 || Array.IndexOf(buf, (byte)0, 0, n) >= 0) return null; // empty or binary
                    return string.Join("\n", Encoding.UTF8.GetString(buf, 0, n).Replace("\r", "").Split('\n').Take(11).Select(l => l.Replace("\t", "  ")).Select(l => l.Length > 44 ? l.Substring(0, 44) + "…" : l));
                }
            }
            catch { return null; }
        }

        static string Short(string path)
        {
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            return path.StartsWith(home, StringComparison.OrdinalIgnoreCase) ? "~" + path.Substring(home.Length) : path;
        }

        // What the preview shows that needs the disk or Windows (a file's size, a picture, a text's first lines, a folder's contents, an app's
        // windows): on a thread pool thread, then the pane is filled in (no layout change: the zones below have fixed sizes)
        void LoadDetail(Hit h)
        {
            bool askWins = h.Kind == "app" && wins == null;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var d = new Detail();
                try
                {
                    string ext = h.File != null ? Path.GetExtension(h.File).TrimStart('.').ToLowerInvariant() : "";
                    if (h.Kind == "file")
                    {
                        d.Len = new FileInfo(h.File).Length;
                        if (ImageExt.Contains(ext) && d.Len > 0 && d.Len < 40L << 20)
                        {
                            var bi = new BitmapImage();
                            bi.BeginInit();
                            bi.UriSource = new Uri(h.File);
                            bi.DecodePixelWidth = 420;
                            bi.CacheOption = BitmapCacheOption.OnLoad;
                            bi.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
                            bi.EndInit();
                            bi.Freeze();
                            d.Thumb = bi;
                        }
                        else if (TextExt.Contains(ext) && d.Len < 20L << 20) d.Text = Peek(h.File);
                    }
                    else if (h.Kind == "folder") d.Names = string.Join("\n", Directory.EnumerateFileSystemEntries(h.File).Take(7).Select(Path.GetFileName));
                    else if (askWins) d.Wins = Windows.List();
                }
                catch { }
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (paneFor != h) return;
                    if (d.Wins != null) wins = d.Wins;
                    if (h.Kind == "app") d.Windows = wins == null ? 0 : wins.Count(w => h.App.Matches(w.Exe, w.Aumid));
                    detail = d;
                    BuildPane(h, d, false);
                }));
            });
        }

        // The pane has fixed zones (picture 150, title 40, details 48, then the actions) and a fixed width, so nothing jumps when the details arrive.
        // First = the selection just moved: the whole pane fades in and slides 8 px; later fills (d != null) only fade in the picture
        void BuildPane(Hit h, Detail d, bool first)
        {
            long t0 = Perf.Now();
            try { BuildPane2(h, d, first); } finally { Perf.Span("BuildPane", t0); }
        }

        void BuildPane2(Hit h, Detail d, bool first)
        {
            if (h == null) { pane.Child = null; return; }
            var sp = new StackPanel();
            string meta = null;
            FrameworkElement view = null;
            switch (h.Kind)
            {
                case "app":
                    {
                        DateTime? when = Recents.When(h.App.Id);
                        int n = d == null ? 0 : d.Windows;
                        meta = (when.HasValue ? "opened " + Recents.Age(when.Value) : "not opened lately") + (n > 0 ? " · " + n + (n == 1 ? " window" : " windows") : "");
                        break;
                    }
                case "file":
                    meta = (h.Modified.HasValue ? "Modified " + Recents.Age(h.Modified.Value) : "") + (d != null ? " · " + Size(d.Len) : "") + "\n" + Short(Path.GetDirectoryName(h.File) ?? "");
                    if (d != null && d.Thumb != null) view = new Image { MaxHeight = 112, MaxWidth = 220, Stretch = Stretch.Uniform, Source = d.Thumb, VerticalAlignment = VerticalAlignment.Center };
                    else if (d != null && d.Text != null) view = Card(d.Text, "Cascadia Mono, Consolas", 10);
                    break;
                case "folder":
                    meta = Short(h.File);
                    if (d != null && !string.IsNullOrEmpty(d.Names)) view = Card(d.Names, "Segoe UI Variable Text, Segoe UI", 11.5);
                    break;
                case "setting": meta = "Windows Settings"; break;
                case "web": meta = "Opens in your browser"; break;
                case "answer": meta = "Enter copies it"; break;
                case "friday": meta = "Ask her instead of searching"; break;
                case "game": meta = "Game"; break;
                default: meta = h.Detail; break;
            }
            bool picture = view != null;
            if (view == null)
            {
                var gl = new TextBlock { Text = h.Glyph ?? Glyph(h), FontFamily = Glyphs, FontSize = 48, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                var g = new Grid();
                g.Children.Add(gl);
                if (!string.IsNullOrEmpty(h.Icon))
                {
                    var im = new Image { Width = 80, Height = 80, VerticalAlignment = VerticalAlignment.Center };
                    g.Children.Add(im);
                    IconWorker.Get(h.Icon, 128, src => { if (src != null) { im.Source = src; gl.Visibility = Visibility.Collapsed; } });
                }
                view = g;
            }
            sp.Children.Add(new Border { Height = 120, ClipToBounds = true, Child = view });
            sp.Children.Add(new TextBlock { Text = h.Kind == "answer" ? h.Ans.Big : h.Name, FontFamily = Theme.Display, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, Height = 40, Margin = new Thickness(0, 8, 0, 0) });
            sp.Children.Add(new TextBlock { Text = meta ?? "", FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, Height = 40 });
            var acts = new StackPanel { Margin = new Thickness(0, 8, 0, 0) };
            foreach (Act a in Acts(h, d))
            {
                Act act = a;
                // two columns: the label (never cut) and, in its own quiet column on the right, the shortcut
                var dp = new Grid();
                dp.ColumnDefinitions.Add(new ColumnDefinition());
                dp.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                dp.Children.Add(new TextBlock { Text = act.Text, FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Primary, VerticalAlignment = VerticalAlignment.Center });
                if (act.Keys != null)
                {
                    var k = new TextBlock { Text = act.Keys, FontFamily = Theme.Text, FontSize = 10.5, Foreground = Theme.Faint, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(14, 0, 0, 0) };
                    Grid.SetColumn(k, 1);
                    dp.Children.Add(k);
                }
                var r = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(10, 7, 10, 7), Margin = new Thickness(0, 0, 0, 2), Background = Brushes.Transparent, Cursor = Cursors.Hand, Child = dp };
                r.MouseEnter += (s, e) => r.Background = Theme.FillHover;
                r.MouseLeave += (s, e) => r.Background = Brushes.Transparent;
                r.MouseLeftButtonUp += (s, e) => { HideAnimated(); act.Run(); e.Handled = true; };
                acts.Children.Add(r);
            }
            string favorite = FavoriteKey(h);
            if (favorite != null)
            {
                bool pinned = FavoriteKeys().Contains(EncodeFavorite(favorite));
                var pin = new Button { Content = pinned ? "Remove favorite" : "Pin to favorites", Margin = new Thickness(0, 4, 0, 0), Padding = new Thickness(8, 4, 8, 4), HorizontalAlignment = HorizontalAlignment.Left };
                pin.Click += (s, e) => ToggleFavorite(h);
                pin.ToolTip = "Ctrl+Shift+P";
                acts.Children.Add(pin);
            }
            sp.Children.Add(acts);
            pane.Child = sp;
            if (!Motion.On("spotlight") || !IsVisible) return;
            if (first) // the pane crossfades and slides in 8 px (a translate)
            {
                var move = new TranslateTransform();
                sp.RenderTransform = move;
                move.BeginAnimation(TranslateTransform.XProperty, Motion.Held(8, 0, 0, Motion.Ms("spotlight", 200), Motion.EmphasizedDecelerate));
                sp.BeginAnimation(UIElement.OpacityProperty, Motion.Held(0, 1, 0, Motion.Ms("spotlight", 160), Motion.Decelerate));
            }
            else if (picture) ((Border)sp.Children[0]).Child.BeginAnimation(UIElement.OpacityProperty, Motion.Held(0, 1, 0, Motion.Ms("spotlight", 160), Motion.Decelerate));
        }

        static Border Card(string text, string font, double size)
        {
            return new Border { CornerRadius = new CornerRadius(6), Background = Theme.Fill, Padding = new Thickness(8, 6, 8, 6), VerticalAlignment = VerticalAlignment.Top, ClipToBounds = true, MaxHeight = 116,
                                Child = new TextBlock { Text = text, FontFamily = new FontFamily(font), FontSize = size, Foreground = Theme.Secondary, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis } };
        }
    }
}
