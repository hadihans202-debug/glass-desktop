// Mission Control (Ctrl+Up or the dock button): every open window glides from where it is into a grid of live
// pictures (DWM thumbnails, drawn by Windows) over the blurred desktop. Click one to jump to it; click empty space,
// press Esc or Ctrl+Up again to go back. Minimized windows are left out, like macOS.
// Each window sits on a card with its app's icon badge on the card's lower edge and the app's name under it. Windows of one app
// are side by side, the most recently used is the biggest. Hover (or arrow to) one: it lifts (grows, shadow) and a red X shows at
// its top-left; middle-click closes it too. Type to filter the windows by name (Esc clears it).
// A strip of the virtual desktops on top (the current one outlined, mini pictures of their windows, a dashed + to add one): click
// one to go there (Desktops.cs: Windows' own shortcuts). Dragging a window onto a desktop is not offered (no safe public call).
// Keys: arrows / Tab move between windows, Enter or Space jumps to it, Delete closes it. A closed window's
// picture leaves and the rest glide into the new grid.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public class MissionControl : GlassWindow
    {
        static MissionControl current;
        static MissionControl kept;      // the window between openings: hidden, not closed (see Retire)
        public static bool Showing { get { return current != null; } }
        public static bool Quiet; // the self-check / bench only: opens far off screen and never takes the foreground
        static System.Diagnostics.Stopwatch opening;
        static bool logged;
        readonly Canvas canvas = new Canvas();
        readonly List<Shot> shots = new List<Shot>();
        double dur = OpenMs, dpi = 1;
        // The shelf of minimized windows along the bottom, above the Dock: an icon and a title each, dimmed; a click restores it
        class Pick { public AppWindow Win; public Border Tile; public FrameworkElement Icon; public string Name; }
        readonly List<Pick> shelf = new List<Pick>();
        Border shelfHost; readonly TranslateTransform shelfMove = new TranslateTransform(); double shelfBlock;
        Rect pickRect = Rect.Empty;       // the shelf tile a minimized pick is restored from (screen pixels): the genie starts there
        const double ShelfW = 88, ShelfH = 86;
        IEasingFunction ease; // the picked glide (Emphasized in / out); null = Classic ease-out cubic
        bool closing;
        readonly DispatcherTimer shrink = new DispatcherTimer { Interval = TimeSpan.FromSeconds(8) }; // hidden this long: made 1x1 (its graphics surfaces are freed)
        double fullW, fullH; bool shrunk;
        readonly DispatcherTimer idle = new DispatcherTimer { Interval = TimeSpan.FromMinutes(2) }; // hidden this long: closed, its graphics memory goes
        IntPtr pick;
        Shot selected;
        string query = "";                 // typed to filter the windows
        Border queryPill; TextBlock queryText, noMatch;
        class Mini { public IntPtr Thumb; public RECT Dest; public bool Inited; }
        readonly List<Mini> minis = new List<Mini>();   // the strip's mini pictures (Windows draws them, like the big ones)
        Canvas stripHost; double stripBlock, lastAlpha = -1;
        List<Guid> deskIds; int curDesk;
        Action afterClose;                              // a desktop picked: switch once this window is gone
        bool settled;                      // the opening glide is over: a lift may glide the pictures
        const double OpenMs = 280, CloseMs = 220, RelayoutMs = 200;

        class Shot
        {
            public AppWindow Win;
            public IntPtr Thumb;
            public int Rank;            // 0 = the window used most recently
            public string AppName;      // what the card says (and what typing filters on, with the title)
            public bool Off;            // filtered out by what was typed
            public Rect From, To;       // physical pixels (this window covers the screen from 0,0)
            public Rect Start, Goal, Now; // the glide in progress
            public RECT Last;           // what the thumbnail was last told
            public bool Inited, Closing; // Closing: WM_CLOSE already sent (a second Delete / X click must not send another)
            public Grid Frame;          // hover area: the card, its badge and name, the shadow and the close button
            public Border Card;         // under the picture (the picture itself is drawn by Windows, on top); outlined white when picked
            public Border Shadow, Badge, Close;
            public TextBlock NameText;
            public ScaleTransform Lift = new ScaleTransform(1, 1);
        }

        public static void Toggle()
        {
            if (current != null) { current.Leave(IntPtr.Zero); return; }
            opening = System.Diagnostics.Stopwatch.StartNew();
            GpuMemory.Used = true; // (its GPU pool stays until Glass restarts: see GpuMemory)
            MissionControl w = kept; kept = null;
            if (w != null && w.Stale()) { w.Close(); w = null; } // (the screen's size or scale changed since: a kept window would keep the old one)
            bool again = w != null;                     // the window kept from the last opening
            if (!again) w = new MissionControl();
            current = w;
            w.idle.Stop(); w.shrink.Stop();
            if (w.shrunk) { w.Width = w.fullW; w.Height = w.fullH; w.shrunk = false; } // (made 1x1 while hidden: full size again before it shows)
            if (again) w.Reset();
            // the screen is read before the window shows, so the picture is clean (not our own black window) and Loaded needn't read again
            new System.Windows.Interop.WindowInteropHelper(w).EnsureHandle();
            w.Refresh();
            w.Show();
            if (again) w.Begin(); // (a new window starts from ContentRendered; a kept one has been rendered before, so that doesn't come again)
            if (Quiet) return;
            Native.TakeForeground(w.Handle); // Alt tap: lets Glass take the foreground (for Esc)
            w.Activate();
        }

        MissionControl()
        {
            Topmost = true;
            RoundCorners = false;
            FlatGlass = true; // (a plain tint over the blurred screen, drawn by the GPU; kept hidden between openings, Closed after 2 min unused so its graphics memory is let go)
            AllowsTransparency = false; // full screen: a see-through window this big would be copied by the CPU every frame
            Milk = -0.25;
            Soften = 14;
            Root.VerticalAlignment = VerticalAlignment.Stretch;
            Sheet.BorderThickness = new Thickness(0);
            Sheet.CornerRadius = new CornerRadius(0);
            Sheet.Background = Brushes.Transparent; // clicks on empty space land here
            Left = Quiet ? -32000 : 0; Top = Quiet ? -32000 : 0; ShowActivated = !Quiet;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;
            fullW = Width; fullH = Height;
            Root.Children.Add(canvas);
            Sheet.MouseLeftButtonUp += (s, e) => Leave(IntPtr.Zero);
            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => Leave(IntPtr.Zero);
            ContentRendered += (s, e) => Begin();
            PreviewTextInput += (s, e) =>
            {
                if (closing || queryText == null || e.Text.Length == 0 || char.IsControl(e.Text[0])) return;
                query += e.Text; Filter(); e.Handled = true;
            };
            idle.Tick += (s, e) => { idle.Stop(); if (current == this) return; Close(); Launchpad.TrimSoon(); };
            shrink.Tick += (s, e) => Shrink();
            Closed += (s, e) =>
            {
                idle.Stop(); shrink.Stop();
                CompositionTarget.Rendering -= Frame;
                Unregister();
                if (kept == this) kept = null;
                if (current == this) current = null;
            };
        }

        // Hidden a few seconds: 1x1, which frees the window's graphics surfaces (hidden, a full-screen one kept 65 MB of shared GPU memory; measured 65 -> 19 MB)
        void Shrink() { shrink.Stop(); if (current != this && !shrunk) { shrunk = true; Width = 1; Height = 1; } }

        bool Stale() { return fullW != SystemParameters.PrimaryScreenWidth || fullH != SystemParameters.PrimaryScreenHeight || Math.Abs(Dpi - Launchpad.ScreenDpi()) > 0.01; }

        // The kept window's state put back for the next opening (everything Begin builds is made again from the windows there are by then)
        void Reset()
        {
            CompositionTarget.Rendering -= Frame;
            Unregister();
            shots.Clear(); canvas.Children.Clear();
            stripHost = null; stripBlock = 0; lastAlpha = -1; deskIds = null;
            shelf.Clear(); shelfHost = null; shelfBlock = 0; shelfMove.Y = 0; pickRect = Rect.Empty;
            selected = null; query = ""; queryPill = null; queryText = null; noMatch = null;
            closing = false; settled = false; pick = IntPtr.Zero; afterClose = null; dur = OpenMs; ease = null;
        }

        void Unregister()
        {
            foreach (Shot x in shots) if (x.Thumb != IntPtr.Zero) { Native.DwmUnregisterThumbnail(x.Thumb); x.Thumb = IntPtr.Zero; }
            foreach (Mini m in minis) Native.DwmUnregisterThumbnail(m.Thumb);
            minis.Clear();
        }

        // Done leaving: the pictures are let go and the window is hidden, not closed. A new full-screen window for every opening cost
        // 50-850 ms and left ~10 MB of the process's memory behind each time (10 openings off screen: 122 -> 252 MB private). Closed after
        // 2 minutes unused (see the idle timer) so its graphics memory still goes.
        void Retire()
        {
            CompositionTarget.Rendering -= Frame;
            Unregister();
            if (current == this) current = null;
            kept = this;
            Hide(); idle.Start(); shrink.Start();
            Action after = afterClose; afterClose = null;
            if (after != null) Dispatcher.BeginInvoke(DispatcherPriority.Background, after);
            if (pick != IntPtr.Zero)
            {
                if (!pickRect.IsEmpty) // (a minimized one from the shelf: the Dock's genie, from its tile)
                {
                    if (!Native.IsWindow(pick)) { } // (closed while Mission Control was open)
                    else if (!Native.IsWindowVisible(pick)) Glass.Windows.Activate(pick, true); // (hid itself to the tray: its tray icon or a second start brings it back; ShowWindow left it frozen)
                    else if (MinimizeFx.Enabled && Native.IsIconic(pick)) MinimizeFx.RestoreFromDock(pick, pickRect);
                    else Glass.Windows.Activate(pick);
                }
                else if (!Gone(pick)) Glass.Windows.Activate(pick); // (not one that hid itself to the tray meanwhile: Activate would show it again)
            }
            pick = IntPtr.Zero; pickRect = Rect.Empty;
            Launchpad.TrimSoon(); // (the working set is trimmed a minute after the last close, not now: the next opening faulted it all back in)
        }

        void Begin()
        {
            if (closing || queryPill != null) return; // (left before it was even drawn, or already made for this opening)
            dpi = Dpi;
            // (the list is in front-to-back order: the position is the recency)
            List<AppWindow> all = Glass.Windows.List();
            var ranked = all.Where(w => !w.Minimized).Select((w, i) => new KeyValuePair<AppWindow, int>(w, i)).ToList();
            List<AppWindow> wins = ranked.GroupBy(k => k.Key.Aumid ?? k.Key.Exe ?? k.Key.Handle.ToString(), StringComparer.OrdinalIgnoreCase)
                .OrderBy(g => g.Min(k => k.Value)).SelectMany(g => g.OrderBy(k => k.Value)).Select(k => k.Key).ToList(); // windows of one app side by side
            foreach (AppWindow w in wins)
            {
                RECT r;
                if (Native.DwmGetWindowAttribute(w.Handle, 9, out r, System.Runtime.InteropServices.Marshal.SizeOf(typeof(RECT))) != 0 || r.Width <= 0) continue; // DWMWA_EXTENDED_FRAME_BOUNDS
                var x = new Shot { Win = w, Rank = ranked.First(k => k.Key == w).Value, From = new Rect(r.Left, r.Top, r.Width, r.Height) };
                x.Now = x.Start = x.From;
                if (Native.DwmRegisterThumbnail(Handle, w.Handle, out x.Thumb) != 0) continue;
                shots.Add(x);
                MakeFrame(x);
            }
            MakeStrip();
            MakeShelf(all.Where(w => w.Minimized && !w.Hidden).ToList());
            Place();
            foreach (Shot x in shots) x.Goal = x.To;
            if (shots.Count == 0 && shelf.Count == 0) ShowEmpty(); // (every window minimized: the shelf is all there is)
            MakeQuery();
            settled = false;
            Pace(OpenMs, 350, Motion.EmphasizedDecelerate);
            fresh = true;
            CompositionTarget.Rendering += Frame;
            Frame(null, null);
            if (opening != null) { if (!logged) Log.Write("mission control: ready in " + opening.ElapsedMilliseconds + " ms, " + shots.Count + " windows"); logged = true; opening = null; } // (timings only, first opening of the session: no titles)
        }

        void ShowEmpty()
        {
            canvas.Children.Add(new TextBlock { Text = "No open windows", FontFamily = Theme.Display, FontSize = 22, Foreground = Theme.Secondary, Margin = new Thickness(Width / 2 - 90, Height / 2 - 20, 0, 0) });
        }

        // The WPF side of one window, under the live picture (drawn by Windows on top of this window, so nothing of ours can overlap it):
        // a card a little bigger than the picture, the app's badge on the card's lower edge, the app's name below, a shadow and the red X
        // that show when it is picked.
        void MakeFrame(Shot x)
        {
            AppEntry app = Catalog.Find(x.Win.Exe, x.Win.Aumid);
            x.AppName = app != null ? app.Name : x.Win.Exe != null ? System.IO.Path.GetFileNameWithoutExtension(x.Win.Exe) : x.Win.Title;
            x.Shadow = new Border { CornerRadius = new CornerRadius(22), Background = new SolidColorBrush(Color.FromArgb(70, 0, 0, 0)), Opacity = 0, IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            x.Card = new Border { CornerRadius = new CornerRadius(14), BorderThickness = new Thickness(2), BorderBrush = Brushes.Transparent, Background = Theme.Fill, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            var icon = new Image { Width = 30, Height = 30, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            x.Badge = new Border { Width = 44, Height = 44, CornerRadius = new CornerRadius(11), Background = new SolidColorBrush(Theme.Light ? Color.FromArgb(0xF0, 0xFF, 0xFF, 0xFF) : Color.FromArgb(0xE6, 0x3A, 0x3A, 0x40)), BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), Child = icon, IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Center };
            x.NameText = Dropdown.Text(x.AppName, 13, Theme.Primary, true);
            x.NameText.HorizontalAlignment = HorizontalAlignment.Center; x.NameText.VerticalAlignment = VerticalAlignment.Top; x.NameText.IsHitTestVisible = false;
            x.Close = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(11), Background = new SolidColorBrush(Color.FromRgb(0xEC, 0x4A, 0x4A)), Opacity = 0, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Top, HorizontalAlignment = HorizontalAlignment.Left, Child = Dropdown.Glyph("\uE711", 10, Brushes.White) };
            x.Frame = new Grid { Background = Brushes.Transparent, RenderTransform = x.Lift };
            x.Frame.Children.Add(x.Shadow); x.Frame.Children.Add(x.Card); x.Frame.Children.Add(x.Badge); x.Frame.Children.Add(x.NameText); x.Frame.Children.Add(x.Close);
            Shot me = x;
            // The app's icon comes from a background thread (nobody waits for it)
            bool perApp = GlassColours.Mode == "perapp"; // Glass colour "Match each app": the card takes the app's colour, from the icon when it arrives
            IconWorker.Get(app != null ? app.Parsing : x.Win.Exe, (int)Math.Round(30 * dpi), src =>
            {
                if (src == null) { icon.Visibility = Visibility.Collapsed; return; }
                icon.Source = src;
                var bmp = src as System.Windows.Media.Imaging.BitmapSource;
                Color[] pair = perApp && bmp != null && bmp.PixelWidth > 0 ? ArtColors.From(bmp, Theme.Light) : null;
                if (pair != null) me.Card.Background = new SolidColorBrush(Color.FromArgb(140, pair[0].R, pair[0].G, pair[0].B));
            });
            x.Frame.MouseEnter += (s, e) => Select(me);
            x.Frame.MouseLeave += (s, e) => { if (selected == me) Select(null); };
            x.Frame.MouseUp += (s, e) => { if (e.ChangedButton == MouseButton.Middle) { e.Handled = true; CloseWindow(me); } };
            x.Frame.MouseLeftButtonUp += (s, e) => e.Handled = true; // (the card's empty space: not "empty desktop")
            x.Card.MouseLeftButtonUp += (s, e) => { e.Handled = true; Leave(me.Win.Handle); };
            x.Close.MouseLeftButtonUp += (s, e) => { e.Handled = true; CloseWindow(me); };
            Dropdown.KeyboardAction(x.Card, "Activate " + x.AppName, () => Leave(me.Win.Handle));
            Dropdown.KeyboardAction(x.Close, "Close " + x.AppName, () => CloseWindow(me));
            x.Close.GotKeyboardFocus += (s, e) => { Select(me); x.Close.BeginAnimation(OpacityProperty, null); x.Close.Opacity = 1; };
            x.Close.LostKeyboardFocus += (s, e) => { if (!x.Frame.IsMouseOver) Select(null); };
            canvas.Children.Add(x.Frame);
        }

        const double Pad = 10, Foot = 34; // the card around a picture: its sides and top, and the room under it for the badge

        // The grid for the windows still there: each Shot's To, and its hover area on the canvas
        void Place()
        {
            List<Shot> vis = Vis();
            double top = (MenuBar.BarHeight + (stripBlock > 0 ? 30 + stripBlock : 40)) * dpi, bottom = (Dock.PillHeight + 24 + shelfBlock) * dpi, side = 60 * dpi, under = (Pad + Foot + 44) * dpi; // (under: the card's foot, the badge's lower half and the name)
            Rect area = new Rect(side, top, Width * dpi - 2 * side, Height * dpi - top - bottom - under);
            List<Rect> cells = Layout(vis.Select(x => x.From.Size).ToList(), area, 28 * dpi, (Pad + Foot + 44 + 24) * dpi);
            var byRecency = vis.OrderBy(x => x.Rank).ToList();
            for (int i = 0; i < vis.Count; i++)
            {
                Shot x = vis[i];
                double k = Math.Max(0.74, 1 - 0.065 * byRecency.IndexOf(x)); // the most recent fills its cell, the others are a little smaller
                Rect c = cells[i];
                double nw = c.Width * k, nh = c.Height * k;
                x.To = new Rect(c.Left + (c.Width - nw) / 2, c.Top + (c.Height - nh) / 2, nw, nh);
                double w = x.To.Width / dpi, h = x.To.Height / dpi, fw = Math.Max(w + 2 * Pad, 150), fh = h + Pad + Foot + 44;
                double cardW = w + 2 * Pad, cardH = h + Pad + Foot;
                x.Card.Width = cardW; x.Card.Height = cardH;
                x.Shadow.Width = cardW + 8; x.Shadow.Height = cardH + 8; x.Shadow.Margin = new Thickness(0, 10, 0, 0);
                x.Badge.Margin = new Thickness(0, cardH - 22, 0, 0);
                x.NameText.Margin = new Thickness(0, cardH + 26, 0, 0); x.NameText.MaxWidth = fw;
                x.Close.Margin = new Thickness((fw - cardW) / 2 - 8, -8, 0, 0);
                x.Frame.Width = fw; x.Frame.Height = fh;
                x.Frame.RenderTransformOrigin = new Point(0.5, (Pad + h / 2) / fh); // (everything grows about the picture's centre)
                Canvas.SetLeft(x.Frame, (x.To.Left + x.To.Width / 2) / dpi - fw / 2);
                Canvas.SetTop(x.Frame, x.To.Top / dpi - Pad);
            }
        }

        List<Shot> Vis() { return shots.Where(x => !x.Off).ToList(); }

        static Rect Grown(Rect r, double k) { return new Rect(r.Left - r.Width * (k - 1) / 2, r.Top - r.Height * (k - 1) / 2, r.Width * k, r.Height * k); }

        // Picked (hover or arrow keys): the white outline, the shadow and the red X show, and it grows 5% (the picture too: Windows draws that)
        void Select(Shot x)
        {
            if (selected == x) return;
            Shot old = selected;
            selected = x;
            if (old != null) Show(old, false);
            if (x != null) Show(x, true);
            if (!settled || closing) return;
            foreach (Shot y in shots) { y.Start = y.Now; y.Goal = y == selected ? Grown(y.To, 1.05) : y.To; }
            Glide(Motion.On("mission") ? 150 : 1);
        }

        void Show(Shot x, bool on)
        {
            x.Card.BorderBrush = on ? Theme.Primary : Brushes.Transparent;
            x.Close.Opacity = on ? 1 : 0;
            int ms = Motion.On("mission") ? 150 : 1;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut }; // (the pictures glide the same way, see Frame)
            x.Shadow.BeginAnimation(OpacityProperty, new DoubleAnimation(on ? 1 : 0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease });
            var grow = new DoubleAnimation(on ? 1.05 : 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
            x.Lift.BeginAnimation(ScaleTransform.ScaleXProperty, grow); x.Lift.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
        }

        // ---- the shelf of minimized windows

        void MakeShelf(List<AppWindow> mins)
        {
            int max = Math.Max(1, (int)((Width - 240) / ShelfW));
            if (mins.Count > max) mins = mins.Take(max).ToList(); // (the most recent ones)
            if (mins.Count == 0) return;
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(10, 8, 10, 8) };
            foreach (AppWindow w in mins)
            {
                AppEntry app = Catalog.Find(w.Exe, w.Aumid);
                string name = app != null ? app.Name : w.Exe != null ? System.IO.Path.GetFileNameWithoutExtension(w.Exe) : w.Title;
                var icon = new Image { Width = 40, Height = 40, HorizontalAlignment = HorizontalAlignment.Center };
                RenderOptions.SetBitmapScalingMode(icon, BitmapScalingMode.HighQuality);
                var glyph = new TextBlock { Text = "\uE737", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 30, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
                IconWorker.Get(app != null ? app.Parsing : w.Exe, (int)Math.Round(40 * dpi), src => { icon.Source = src; if (src == null) glyph.Visibility = Visibility.Visible; }); // (no program path to take an icon from: Windows' generic window glyph)
                var iconBox = new Grid { Width = 40, Height = 40, HorizontalAlignment = HorizontalAlignment.Center }; iconBox.Children.Add(icon); iconBox.Children.Add(glyph);
                var cap = new TextBlock { Text = string.IsNullOrEmpty(w.Title) ? name : w.Title, FontFamily = Theme.Text, FontSize = 11.5, Foreground = Theme.Secondary, TextAlignment = TextAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis, Width = ShelfW - 12, Margin = new Thickness(0, 4, 0, 0) };
                var col = new StackPanel(); col.Children.Add(iconBox); col.Children.Add(cap);
                var tile = new Border { Width = ShelfW - 4, Margin = new Thickness(2, 0, 2, 0), Padding = new Thickness(0, 4, 0, 4), CornerRadius = new CornerRadius(12), Background = Brushes.Transparent, Cursor = Cursors.Hand, Opacity = 0.72, Child = col };
                var me = new Pick { Win = w, Tile = tile, Icon = icon, Name = name + " " + w.Title };
                tile.MouseEnter += (s, e) => { tile.Opacity = 1; tile.Background = Theme.FillHover; };
                tile.MouseLeave += (s, e) => { tile.Opacity = 0.72; tile.Background = Brushes.Transparent; };
                tile.MouseLeftButtonDown += (s, e) => e.Handled = true;
                tile.MouseLeftButtonUp += (s, e) => { e.Handled = true; RestoreMin(me); };
                row.Children.Add(tile);
                shelf.Add(me);
            }
            var pill = new Border { CornerRadius = new CornerRadius(24), Background = Theme.Fill, BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), Child = row, HorizontalAlignment = HorizontalAlignment.Center };
            shelfHost = new Border { Width = Width, Child = pill, Opacity = 0, RenderTransform = shelfMove };
            Canvas.SetLeft(shelfHost, 0); Canvas.SetTop(shelfHost, Height - Dock.PillHeight - 24 - ShelfH - 6);
            canvas.Children.Add(shelfHost);
            shelfBlock = ShelfH + 18;
        }

        // A minimized window picked: Mission Control leaves, then the Dock's genie brings it back from its tile
        void RestoreMin(Pick p)
        {
            if (closing) return;
            Point o = p.Icon.PointToScreen(new Point(0, 0));
            pickRect = new Rect(o.X, o.Y, p.Icon.ActualWidth * dpi, p.Icon.ActualHeight * dpi);
            Leave(p.Win.Handle);
        }

        // ---- the desktops strip

        void MakeStrip()
        {
            deskIds = Desktops.All();
            if (deskIds.Count == 0) return;
            Guid cur = Desktops.Current(deskIds);
            curDesk = Math.Max(0, deskIds.IndexOf(cur));
            Dictionary<Guid, List<DeskWin>> others = Desktops.Others(cur);
            int n = Math.Min(deskIds.Count, 8);
            double tw = Math.Max(96, Math.Min(210, (Width - 260) / (n + 0.6) - 16)), th = Math.Round(tw * Height / Width), gap = 16, plusW = Math.Round(tw * 0.55);
            double x0 = (Width - (n * (tw + gap) + plusW)) / 2, y0 = MenuBar.BarHeight + 18;
            stripBlock = th + 26;
            stripHost = new Canvas { Opacity = 0 };
            canvas.Children.Add(stripHost);
            double sw = Width * dpi, sh = Height * dpi;
            for (int i = 0; i < n; i++)
            {
                int k = i;
                bool isCur = i == curDesk;
                var inner = new Canvas();
                var tile = new Border { Width = tw, Height = th, CornerRadius = new CornerRadius(10), Background = Theme.Fill, BorderThickness = new Thickness(2), BorderBrush = isCur ? Theme.Primary : Theme.Faint, ClipToBounds = true, Cursor = Cursors.Hand, Child = inner };
                tile.MouseEnter += (s, e) => { if (!isCur) tile.Background = Theme.FillHover; };
                tile.MouseLeave += (s, e) => tile.Background = Theme.Fill;
                tile.MouseLeftButtonUp += (s, e) => { e.Handled = true; PickDesktop(k - curDesk, false); };
                tile.MouseLeftButtonDown += (s, e) => e.Handled = true;
                double left = x0 + i * (tw + gap);
                Canvas.SetLeft(tile, left); Canvas.SetTop(tile, y0);
                stripHost.Children.Add(tile);
                var label = new TextBlock { Text = "Desktop " + (i + 1), FontFamily = Theme.Text, FontSize = 12, Foreground = isCur ? Theme.Primary : Theme.Secondary, Width = tw, TextAlignment = TextAlignment.Center, IsHitTestVisible = false };
                Canvas.SetLeft(label, left); Canvas.SetTop(label, y0 + th + 6);
                stripHost.Children.Add(label);
                // its windows, back to front: a silhouette with the app's icon (shown if Windows draws no picture), and the picture over it
                var wins = isCur ? shots.OrderByDescending(x => x.Rank).Select(x => new DeskWin { Handle = x.Win.Handle, Box = x.From, Exe = x.Win.Exe, Aumid = x.Win.Aumid }).ToList()
                    : others.ContainsKey(deskIds[i]) ? Enumerable.Reverse(others[deskIds[i]]).ToList() : new List<DeskWin>();
                foreach (DeskWin w in wins)
                {
                    Rect r = Rect.Intersect(w.Box, new Rect(0, 0, sw, sh));
                    if (r.IsEmpty || r.Width < 8 || r.Height < 8) continue;
                    double mx = 2 + r.Left / sw * (tw - 4), my = 2 + r.Top / sh * (th - 4), mw = r.Width / sw * (tw - 4), mh = r.Height / sh * (th - 4);
                    var sil = new Border { Width = mw, Height = mh, CornerRadius = new CornerRadius(3), Background = Theme.FillHover2 };
                    Canvas.SetLeft(sil, mx - 2); Canvas.SetTop(sil, my - 2); // (inside the tile's 2 px border)
                    if (mw >= 26 && mh >= 26)
                    {
                        var ic = new Image { Width = 18, Height = 18, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                        AppEntry app = Catalog.Find(w.Exe, w.Aumid);
                        IconWorker.Get(app != null ? app.Parsing : w.Exe, (int)Math.Round(18 * dpi), src => ic.Source = src);
                        sil.Child = ic;
                    }
                    inner.Children.Add(sil);
                    IntPtr th2;
                    if (Native.DwmRegisterThumbnail(Handle, w.Handle, out th2) != 0) continue;
                    var m = new Mini { Thumb = th2 };
                    m.Dest = new RECT { Left = (int)((left + mx) * dpi), Top = (int)((y0 + my) * dpi), Right = (int)((left + mx + mw) * dpi), Bottom = (int)((y0 + my + mh) * dpi) };
                    minis.Add(m);
                }
            }
            // the dashed + : a new desktop
            double pl = x0 + n * (tw + gap);
            var plus = new Grid { Width = plusW, Height = th, Background = Brushes.Transparent, Cursor = Cursors.Hand };
            plus.Children.Add(new System.Windows.Shapes.Rectangle { RadiusX = 10, RadiusY = 10, Stroke = Theme.Secondary, StrokeThickness = 1.5, StrokeDashArray = new DoubleCollection { 4, 3 }, Margin = new Thickness(1) });
            var pg = Dropdown.Glyph("\uE710", 18, Theme.Secondary); pg.HorizontalAlignment = HorizontalAlignment.Center; pg.VerticalAlignment = VerticalAlignment.Center;
            plus.Children.Add(pg);
            plus.MouseLeftButtonDown += (s, e) => e.Handled = true;
            plus.MouseLeftButtonUp += (s, e) => { e.Handled = true; PickDesktop(0, true); };
            Canvas.SetLeft(plus, pl); Canvas.SetTop(plus, y0);
            stripHost.Children.Add(plus);
        }

        // Go to another desktop (or make one): this closes first, then Windows' own shortcut is pressed
        void PickDesktop(int delta, bool add)
        {
            if (closing) return;
            if (delta != 0 || add) afterClose = () => Desktops.Go(delta, add);
            Leave(IntPtr.Zero);
        }

        // The strip's opacity: the WPF side, and the mini pictures (Windows draws those, so it is told)
        void Fade(double alpha)
        {
            lastAlpha = alpha;
            if (stripHost != null) stripHost.Opacity = alpha;
            if (shelfHost != null) { shelfHost.Opacity = alpha; shelfMove.Y = (1 - alpha) * 14; } // (the shelf slides up a little as it fades in)
            byte o = (byte)Math.Max(0, Math.Min(255, alpha * 255));
            foreach (Mini m in minis)
            {
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = m.Inited ? 0x4 : 0x1 | 0x4 | 0x8 | 0x10, rcDestination = m.Dest, opacity = o, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(m.Thumb, ref props);
                m.Inited = true;
            }
        }

        // ---- typing filters the windows by app name or title (the text is only held here and shown, never logged)

        void MakeQuery()
        {
            queryText = new TextBlock { FontFamily = Theme.Display, FontSize = 18, Foreground = Theme.Primary };
            queryPill = new Border { CornerRadius = new CornerRadius(18), Padding = new Thickness(18, 7, 18, 8), Background = Theme.Fill, BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), Child = queryText, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
            Canvas.SetTop(queryPill, MenuBar.BarHeight + 14);
            canvas.Children.Add(queryPill);
            noMatch = new TextBlock { Text = "No window matches", FontFamily = Theme.Display, FontSize = 20, Foreground = Theme.Secondary, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
            Canvas.SetTop(noMatch, Height / 2 - 14);
            canvas.Children.Add(noMatch);
        }

        void Filter()
        {
            if (queryText == null) return; // (Begin hasn't run)
            string q = query.Trim();
            foreach (Shot x in shots)
            {
                bool on = q.Length == 0 || (x.AppName ?? "").IndexOf(q, StringComparison.CurrentCultureIgnoreCase) >= 0 || (x.Win.Title ?? "").IndexOf(q, StringComparison.CurrentCultureIgnoreCase) >= 0;
                if (x.Off == !on) continue;
                x.Off = !on;
                x.Frame.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = 0x8, fVisible = on }; // DWM_TNP_VISIBLE
                Native.DwmUpdateThumbnailProperties(x.Thumb, ref props);
            }
            if (selected != null && selected.Off) { Show(selected, false); selected = null; }
            int shelfOn = 0; // (shelf tiles that match)
            if (shelfHost != null)
            {
                foreach (Pick p in shelf) { bool m = q.Length == 0 || p.Name.IndexOf(q, StringComparison.CurrentCultureIgnoreCase) >= 0; p.Tile.Visibility = m ? Visibility.Visible : Visibility.Collapsed; if (m) shelfOn++; }
                shelfHost.Visibility = shelfOn > 0 ? Visibility.Visible : Visibility.Collapsed;
            }
            queryText.Text = query;
            queryPill.Visibility = query.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            queryPill.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(queryPill, (Width - queryPill.DesiredSize.Width) / 2);
            noMatch.Visibility = (shots.Count > 0 || shelf.Count > 0) && Vis().Count == 0 && shelfOn == 0 ? Visibility.Visible : Visibility.Collapsed;
            Canvas.SetLeft(noMatch, Width / 2 - 100);
            List<Shot> vis = Vis();
            if (vis.Count == 0) return;
            Place();
            foreach (Shot y in vis) { y.Start = y.Now; y.Goal = y == selected ? Grown(y.To, 1.05) : y.To; }
            Glide(RelayoutMs);
        }

        void OnKey(object s, KeyEventArgs e)
        {
            if (closing) return;
            if (selected != null && e.Key == Key.Enter && Keyboard.FocusedElement == selected.Close) return;
            e.Handled = true;
            switch (e.Key)
            {
                case Key.Escape: if (query.Length > 0) { query = ""; Filter(); } else Leave(IntPtr.Zero); break;
                case Key.Back: if (query.Length > 0) { query = query.Substring(0, query.Length - 1); Filter(); } break;
                case Key.Space: if (query.Length > 0) { query += " "; Filter(); break; } goto case Key.Enter;
                case Key.Enter:
                    {
                        List<Shot> vis = Vis();
                        Shot go = selected ?? (vis.Count == 1 ? vis[0] : null);
                        if (go != null) Leave(go.Win.Handle);
                        else if (vis.Count == 0) { Pick m = shelf.FirstOrDefault(x => x.Tile.Visibility == Visibility.Visible); if (m != null) RestoreMin(m); } // (no window matches: the first minimized one that does)
                        break;
                    }
                case Key.Delete: if (selected != null) CloseWindow(selected); break;
                case Key.Tab: case Key.Right: case Key.Left: case Key.Up: case Key.Down: Step(e.Key); break;
                default: e.Handled = false; break;
            }
        }

        // Arrows go to the nearest window in that direction; Tab (Shift+Tab) walks the list
        void Step(Key k)
        {
            List<Shot> vis = Vis();
            if (vis.Count == 0) return;
            if (selected == null) { Select(vis[0]); return; }
            if (k == Key.Tab) { int i = vis.IndexOf(selected), n = vis.Count; Select(vis[(i + (Keyboard.Modifiers == ModifierKeys.Shift ? n - 1 : 1)) % n]); return; }
            Point c = Center(selected);
            Shot best = null;
            double bestScore = double.MaxValue;
            foreach (Shot x in vis)
            {
                if (x == selected) continue;
                double dx = Center(x).X - c.X, dy = Center(x).Y - c.Y;
                double along = k == Key.Right ? dx : k == Key.Left ? -dx : k == Key.Down ? dy : -dy, across = (k == Key.Right || k == Key.Left) ? dy : dx;
                if (along < 5) continue;
                double score = along + 2 * Math.Abs(across);
                if (score < bestScore) { bestScore = score; best = x; }
            }
            if (best != null) Select(best);
        }

        static Point Center(Shot x) { return new Point(x.To.Left + x.To.Width / 2, x.To.Top + x.To.Height / 2); }

        // Gone like in the window list: not visible, or cloaked
        static bool Gone(IntPtr h) { return !Native.IsWindowVisible(h) || Native.Cloaked(h); }

        // WM_CLOSE like the taskbar's: the app may ask to save first. Once the window is gone its picture leaves and the rest glide into the new grid.
        // A save prompt (it would open behind this full-screen window), or still there after 6 s: leave Mission Control to that window, which brings it forward.
        void CloseWindow(Shot x)
        {
            if (closing || x.Closing) return;
            x.Closing = true;
            Glass.Windows.Close(x.Win.Handle);
            int tries = 0;
            var wait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            wait.Tick += (s, e) =>
            {
                if (closing || !shots.Contains(x)) { wait.Stop(); return; }
                IntPtr h = x.Win.Handle;
                if (Gone(h)) { wait.Stop(); Remove(x); return; }
                IntPtr popup = Glass.Windows.GetLastActivePopup(h);
                bool prompt = popup != h && popup != IntPtr.Zero && Native.IsWindowVisible(popup); // a save box, which would open behind this full-screen window
                if (!prompt && ++tries < 24) return; // (no prompt: a slow app is given 6 s to close)
                wait.Stop();
                x.Closing = false;
                Leave(h);
            };
            wait.Start();
        }

        void Remove(Shot x)
        {
            if (x.Thumb != IntPtr.Zero) Native.DwmUnregisterThumbnail(x.Thumb);
            canvas.Children.Remove(x.Frame);
            if (selected == x) selected = null;
            shots.Remove(x);
            if (shots.Count == 0) { if (shelf.Count == 0) ShowEmpty(); return; }
            if (Vis().Count == 0) return;
            Place();
            foreach (Shot y in Vis()) { y.Start = y.Now; y.Goal = y == selected ? Grown(y.To, 1.05) : y.To; }
            Glide(RelayoutMs);
        }

        void Glide(double ms)
        {
            dur = ms;
            ease = null;
            fresh = true;
            CompositionTarget.Rendering -= Frame;
            CompositionTarget.Rendering += Frame;
        }

        // Rows and columns that make the pictures as big as possible; each keeps its window's shape, never upscaled
        public static List<Rect> Layout(List<Size> sizes, Rect area, double gap) { return Layout(sizes, area, gap, gap); }

        // (gapY: the rows need room under each picture for the card's foot, the badge and the name)
        public static List<Rect> Layout(List<Size> sizes, Rect area, double gapX, double gapY)
        {
            var best = new List<Rect>();
            double bestArea = -1;
            int n = sizes.Count;
            for (int cols = 1; cols <= Math.Max(1, n); cols++)
            {
                int rows = (n + cols - 1) / cols;
                double cw = (area.Width - gapX * (cols - 1)) / cols, ch = (area.Height - gapY * (rows - 1)) / rows;
                if (cw <= 0 || ch <= 0) continue;
                var cells = new List<Rect>();
                double total = 0;
                for (int i = 0; i < n; i++)
                {
                    int r = i / cols, c = i % cols, inRow = Math.Min(cols, n - r * cols);
                    double k = Math.Min(1, Math.Min(cw / sizes[i].Width, ch / sizes[i].Height));
                    double w = sizes[i].Width * k, h = sizes[i].Height * k;
                    double rowLeft = area.Left + (area.Width - (inRow * cw + (inRow - 1) * gapX)) / 2; // a short last row is centred
                    double x = rowLeft + c * (cw + gapX) + (cw - w) / 2, y = area.Top + r * (ch + gapY) + (ch - h) / 2;
                    cells.Add(new Rect(x, y, w, h));
                    total += w * h;
                }
                if (total > bestArea) { bestArea = total; best = cells; }
            }
            return best;
        }

        // --shot self-check for Layout: nothing overlaps or leaves the area, shapes are kept
        public static string LayoutCheck()
        {
            var area = new Rect(0, 0, 1600, 900);
            var sizes = new List<Size> { new Size(1920, 1080), new Size(800, 600), new Size(400, 900), new Size(2880, 1800), new Size(1000, 1000) };
            List<Rect> cells = Layout(sizes, area, 20);
            bool ok = cells.Count == sizes.Count;
            for (int i = 0; ok && i < cells.Count; i++)
            {
                ok = area.Contains(cells[i]) && Math.Abs(cells[i].Width / cells[i].Height - sizes[i].Width / sizes[i].Height) < 0.01;
                for (int j = 0; ok && j < i; j++) ok = !cells[i].IntersectsWith(cells[j]) || Rect.Intersect(cells[i], cells[j]).Width * Rect.Intersect(cells[i], cells[j]).Height < 1;
            }
            string why = ok && App.Wpf != null ? Cycles() : null; // (only where the app is running: the bench without one skips it)
            return (ok && why == null ? "PASS" : "FAIL " + why) + " Mission Control layout check: " + sizes.Count + " windows fit without overlapping" + (App.Wpf != null ? ", five openings reuse one window, the minimized shelf is made again each time" : "");
        }

        // Five openings and leavings, far off screen (the glide skipped: Retire straight away): the one window every time, its pictures made
        // again each time and none left over, hidden when done. null = fine, otherwise what went wrong.
        static string Cycles()
        {
            if (current != null) return "Mission Control is open: close it and run again";
            if (kept != null) { kept.Close(); kept = null; } // (the real one, hidden: closed, it is made again at the next opening)
            bool quiet = Quiet, used = GpuMemory.Used; Quiet = true;
            MissionControl first = null;
            try
            {
                for (int i = 0; i < 5; i++)
                {
                    Toggle();
                    MissionControl w = current;
                    if (w == null || !w.IsVisible) return "opening " + i + " didn't show";
                    if (first == null) first = w; else if (w != first) return "a new window for opening " + i;
                    if (i > 0 && w.canvas.Children.OfType<Grid>().Count() != w.shots.Count) return "the pictures weren't made again (" + w.canvas.Children.Count + " on the canvas for " + w.shots.Count + " windows)";
                    if (i > 0 && (w.shelf.Count > 0) != (w.shelfHost != null)) return "the shelf and its tiles disagree";
                    if (i > 0 && w.shelfHost != null && (w.canvas.Children.Cast<UIElement>().Count(c => c == w.shelfHost) != 1 || ((StackPanel)((Border)w.shelfHost.Child).Child).Children.Count != w.shelf.Count)) return "the shelf wasn't made again";
                    if (i > 0 && (w.shrunk || w.Width != w.fullW || w.Height != w.fullH || w.Stale())) return "opening " + i + " didn't get its full size back";
                    string real = Launchpad.RealSize(w); if (real != null) return "opening " + i + ": " + real;
                    if (i == 0) w.Leave(IntPtr.Zero); // (a new window left before Begin ran, as Esc or a double Alt can: straight to Retire)
                    else { w.closing = true; w.Retire(); }
                    if (w.IsVisible || kept != w || current != null || w.minis.Count != 0 || !w.shrink.IsEnabled) return "leaving " + i + " didn't hide it";
                    if (i == 2) { w.Shrink(); if (!w.shrunk || w.Width != 1) return "it wasn't made 1x1"; }
                }
                int n = System.Windows.Application.Current.Windows.OfType<MissionControl>().Count();
                return n == 1 ? null : "the window count is " + n;
            }
            catch (Exception e) { return e.GetType().Name; }
            finally { Quiet = quiet; GpuMemory.Used = used; if (first != null) { try { first.Close(); } catch { } } kept = null; current = null; }
        }

        TimeSpan began; bool fresh; // frames are timed by their own clock (DateTime moves in 15.6 ms steps: the glide juddered)
        void Frame(object s, EventArgs e)
        {
            // (called directly once before showing, with no frame: the pictures start where they are)
            var re = e as RenderingEventArgs;
            double t = 0;
            if (re != null)
            {
                if (fresh) { fresh = false; began = re.RenderingTime; }
                t = Math.Min(1, (re.RenderingTime - began).TotalMilliseconds / dur);
            }
            double p = ease != null ? ease.Ease(t) : 1 - Math.Pow(1 - t, 3); // ease out
            double alpha = closing ? 1 - p : settled ? 1 : p; // the strip fades in with the opening and out with the closing
            if ((stripHost != null || shelfHost != null) && alpha != lastAlpha) Fade(alpha);
            foreach (Shot x in shots)
            {
                if (x.Off) continue;
                x.Now = new Rect(Lerp(x.Start.Left, x.Goal.Left, p), Lerp(x.Start.Top, x.Goal.Top, p), Lerp(x.Start.Width, x.Goal.Width, p), Lerp(x.Start.Height, x.Goal.Height, p));
                var r = new RECT { Left = (int)x.Now.Left, Top = (int)x.Now.Top, Right = (int)x.Now.Right, Bottom = (int)x.Now.Bottom };
                if (x.Inited && r.Left == x.Last.Left && r.Top == x.Last.Top && r.Right == x.Last.Right && r.Bottom == x.Last.Bottom) continue; // (nothing moved: no call into Windows)
                // the first call also sets what stays: opaque, visible, the whole window (not just its client area)
                var props = new DWM_THUMBNAIL_PROPERTIES { dwFlags = x.Inited ? 0x1 : 0x1 | 0x4 | 0x8 | 0x10, rcDestination = r, opacity = 255, fVisible = true, fSourceClientAreaOnly = false };
                Native.DwmUpdateThumbnailProperties(x.Thumb, ref props);
                x.Inited = true; x.Last = r;
            }
            if (t < 1) return;
            CompositionTarget.Rendering -= Frame;
            settled = !closing;
            if (closing) Retire();
        }

        // Back to the desktop: every picture glides back to its window, then this closes (and the picked window comes forward)
        void Leave(IntPtr window)
        {
            if (closing) return;
            closing = true;
            pick = window;
            if (queryPill != null) queryPill.Visibility = noMatch.Visibility = Visibility.Collapsed; // (null: left before Begin ran, a new window's first moments)
            foreach (Shot x in shots) { x.Frame.Visibility = Visibility.Collapsed; x.Start = x.Now; x.Goal = x.From; }
            if (shots.Count == 0 || !IsLoaded || queryPill == null) { Retire(); return; }
            Glide(CloseMs);
            Pace(CloseMs, 280, Motion.EmphasizedAccelerate);
        }

        // Settings > Animations "Mission Control": the picked glide (350 ms open, 280 ms close), Classic, or at once
        void Pace(double classic, double picked, IEasingFunction look)
        {
            bool rich = Motion.Rich("mission");
            dur = !Motion.On("mission") ? 1 : rich ? Motion.Ms("mission", picked) : classic;
            ease = rich ? look : null;
        }

        static double Lerp(double a, double b, double t) { return a + (b - a) * t; }
    }
}
