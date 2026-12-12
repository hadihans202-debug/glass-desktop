// Widget gallery (right-click any widget > Edit Widgets…): shelves on the left, live previews on the right (each widget's
// own content at half size; S / M / L, shelves, search and add/remove animate FLIP-style: laid out once, then transforms and clips), S / M / L before adding, "+ Add" (next free spot) or drag a preview onto the desktop, and
// "Edit widgets" (the desktop widgets wiggle with a red remove dot).
// New widgets: System (CPU/GPU temperature and fans from the ASUS firmware, RAM, power mode), Screen Time (which
// apps were in front today, counted here on this PC only) and World Clock.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Data;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public static class WidgetGallery
    {
        static readonly string[] Shelves = { "All", "Time", "System", "Media", "Productivity", "Added" };
        static string shelf = "All", query = "";
        static readonly List<WidgetWindow> lent = new List<WidgetWindow>(); // widgets whose content is in the gallery now
        static Dropdown hooked; // the open gallery (follows widget changes until it closes)
        static Panel shownGrid; // its previews (FLIP: tiles glide to their new places)
        static Action refresh; // after a widget is added or removed, or edit mode changes: only what changed is redrawn
        internal static Action<string> PerfShelf; // (the perf check picks a shelf and a size as clicks would)
        internal static readonly Dictionary<string, Action<int>> PerfSize = new Dictionary<string, Action<int>>();
        const double Scale = 0.55, TileWidth = 2 * 10 + 360 * Scale; // (a Large preview fits a tile)
        static readonly Brush Green = WidgetWindow.Freeze(new SolidColorBrush(Color.FromRgb(48, 209, 88)));

        public static void Open() { Dropdown.Toggle("widgets", null, 830, Fill); }

        // Previews give their content back; on close the ones not on the desktop also stop their timers
        static void Release(bool closing)
        {
            foreach (WidgetWindow w in lent)
            {
                w.Return();
                if (!closing || Widgets.Kinds().Any(k => k.Key == w.Key && Widgets.Enabled(k))) continue;
                if (!w.WasShown && App.Widgets != null) App.Widgets.Forget(w); // (made for its preview only: closed, with its timers and handlers)
                else w.Pause(true);
            }
            lent.Clear();
        }

        internal static long BuildMs; // (perf check: how long the last fill took)
        internal static void Fill(Dropdown d) // (internal: MenuCheck)
        {
            var took = System.Diagnostics.Stopwatch.StartNew();
            try { FillIn(d); } finally { BuildMs = took.ElapsedMilliseconds; }
        }

        static void FillIn(Dropdown d)
        {
            Release(false);
            Widgets ws = App.Widgets;
            if (hooked != d && ws != null)
            {
                hooked = d;
                Action redo = () => d.Dispatcher.BeginInvoke(DispatcherPriority.ContextIdle, new Action(() => { if (d.IsVisible && refresh != null) refresh(); })); // (after the widget's own changes are laid out)
                ws.Changed += redo;
                d.Closed += (s, e) => { ws.Changed -= redo; Release(true); if (hooked == d) { hooked = null; shownGrid = null; refresh = null; PerfShelf = null; PerfSize.Clear(); } }; // (the statics let go of the closed menu's tiles)
            }
            // Header: "Widgets", Search, Edit widgets / Done
            var head = new DockPanel { Margin = new Thickness(10, 6, 6, 10) };
            var right = new StackPanel { Orientation = Orientation.Horizontal };
            var grid = new WrapPanel { ItemWidth = TileWidth + 8, VerticalAlignment = VerticalAlignment.Top }; // (3 a row; each row as tall as its tallest preview)
            shownGrid = grid;
            PerfSize.Clear();
            Action<bool> fillGrid = null;
            right.Children.Add(Search(() => fillGrid(true)));
            Border edit = null;
            Action editButton = () =>
            {
                if (edit != null) right.Children.Remove(edit);
                edit = Button(ws.Editing ? "Done" : "Edit widgets", ws.Editing, () => ws.Edit(!ws.Editing));
                right.Children.Add(edit);
            };
            if (ws != null) editButton();
            DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
            head.Children.Add(right);
            head.Children.Add(Dropdown.Text("Widgets", 15, Theme.Primary, true));
            d.Add(head);
            if (ws == null) { d.Add(Dropdown.Info("Desktop widgets are switched off in Glass Settings.")); return; }

            // Shelves on the left, previews on the right
            var side = new StackPanel { Width = 128, Margin = new Thickness(0, 0, 8, 0) };
            DockPanel.SetDock(side, System.Windows.Controls.Dock.Left);
            var main = new DockPanel();
            main.Children.Add(side);
            main.Children.Add(grid);
            d.Add(main);
            Action fillSide = null;
            fillSide = () =>
            {
                side.Children.Clear();
                foreach (string name in Shelves)
                {
                    string n = name;
                    Border row = n == shelf ? Dropdown.Row(null, n, null, false, null) : Dropdown.Row(null, n, null, false, () => PerfShelf(n));
                    if (n == shelf) row.Background = Theme.FillHover;
                    side.Children.Add(row);
                }
            };
            var tiles = new Dictionary<string, FrameworkElement>(); // built once per fill, kept while the shelf or search changes
            var tileOn = new Dictionary<string, bool>(); // added when its tile was built
            fillGrid = fit =>
            {
                var before = fit ? Places() : null;
                grid.Children.Clear();
                foreach (Widgets.Kind k in Widgets.Kinds())
                {
                    bool on = Widgets.Enabled(k);
                    if (shelf == "Added" ? !on : shelf != "All" && k.Shelf != shelf) continue;
                    if (query.Length > 0 && k.Name.IndexOf(query, StringComparison.OrdinalIgnoreCase) < 0) continue;
                    FrameworkElement t;
                    if (!tiles.TryGetValue(k.Key, out t)) { tiles[k.Key] = t = Tile(d, ws, k, on); tileOn[k.Key] = on; }
                    grid.Children.Add(t);
                }
                if (grid.Children.Count == 0) grid.Children.Add(Dropdown.Info(shelf == "Added" ? "No widgets added" : "No widgets"));
                if (!fit) return;
                grid.UpdateLayout(); // (before the menu reads its height: WPF hadn't re-measured the panel around the grid, so the glass kept the old height)
                d.Fit();
                Glide(before);
            };
            PerfShelf = n => { shelf = n; fillSide(); fillGrid(true); };
            refresh = () =>
            {
                editButton();
                foreach (Widgets.Kind k in Widgets.Kinds()) { bool was; if (tileOn.TryGetValue(k.Key, out was) && was != Widgets.Enabled(k)) { tiles.Remove(k.Key); tileOn.Remove(k.Key); } } // (made again: lent content or a live picture)
                fillGrid(true);
            };
            fillSide();
            fillGrid(false);
        }

        // One widget: its live preview (drag it onto the desktop), name, S / M / L, "+ Add" or a green tick and "Remove"
        static FrameworkElement Tile(Dropdown d, Widgets ws, Widgets.Kind k, bool on)
        {
            int size = WidgetWindow.SizeOf(k.Key);
            WidgetWindow w = ws.Instance(k);
            Border face;
            bool live = w.IsVisible && w.Face.ActualWidth > 0;
            if (live) // on the desktop: a live picture of it (its content can't be in two places); follows its size
            {
                var pic = new Rectangle { Fill = new VisualBrush(w.Face) };
                pic.SetBinding(FrameworkElement.WidthProperty, new Binding("ActualWidth") { Source = w.Face });
                pic.SetBinding(FrameworkElement.HeightProperty, new Binding("ActualHeight") { Source = w.Face });
                face = new Border { Padding = w.Face.Margin, Child = pic };
            }
            else
            {
                face = new Border { Width = WidgetWindow.Sizes[size], Child = w.Lend() };
                lent.Add(w);
                w.Pause(false);
            }
            var card = new Border { CornerRadius = new CornerRadius(22), Background = Theme.Fill, Child = face, IsHitTestVisible = false, LayoutTransform = new ScaleTransform(Scale, Scale), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top };
            var holder = new Grid();
            holder.Children.Add(card);
            var stage = new Border { MaxHeight = 230, ClipToBounds = true, Background = Brushes.Transparent, Child = holder, Cursor = Cursors.Hand, ToolTip = on ? null : "Drag onto the desktop" };
            Func<double> tall = () => w.Face.ActualHeight > 0 ? w.Face.ActualHeight + w.Face.Margin.Top + w.Face.Margin.Bottom : 200;
            if (!on) Draggable(stage, d, ws, k, tall);

            var foot = new DockPanel { Margin = new Thickness(0, 6, 0, 0) };
            var sizes = new StackPanel { Orientation = Orientation.Horizontal };
            var chips = new Border[3];
            Action paint = () =>
            {
                for (int i = 0; i < 3; i++)
                {
                    var t = (TextBlock)chips[i].Child;
                    t.Foreground = i == size ? Theme.Primary : Theme.Faint;
                    t.FontWeight = i == size ? FontWeights.SemiBold : FontWeights.Normal;
                    chips[i].Background = i == size ? Theme.FillHover : Brushes.Transparent;
                }
            };
            // S / M / L: the new size is laid out once, then the card's shape grows or shrinks to it (an animated clip) while
            // a picture of the old one scales and fades away over it: no text stretches, no layout per frame
            Action<int> resize = sz =>
            {
                if (sz == size) return;
                var before = Places(); // (a taller or shorter preview moves the rows under it)
                var old = new Size(card.ActualWidth, card.ActualHeight);
                Image ghost = Motion.On("widgets") && old.Width > 0 ? Snapshot(card, old, d.Dpi) : null;
                size = sz;
                paint();
                Action morph = () => { holder.UpdateLayout(); d.Fit(); Glide(before); Morph(holder, card, old, ghost); };
                if (!live) { w.Resize(sz); face.Width = WidgetWindow.Sizes[sz]; morph(); return; }
                SizeChangedEventHandler once = null;
                once = (o, e) => { w.Face.SizeChanged -= once; d.Dispatcher.BeginInvoke(DispatcherPriority.Loaded, morph); };
                w.Face.SizeChanged += once;
                w.Resize(sz); // (the widget on the desktop resizes once; the preview follows its laid-out size)
            };
            PerfSize[k.Key] = resize;
            for (int i = 0; i < 3; i++)
            {
                int sz = i;
                var t = Dropdown.Text("SML"[i].ToString(), 11.5, Theme.Faint, false);
                t.HorizontalAlignment = HorizontalAlignment.Center;
                var b = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(5), Child = t, Cursor = Cursors.Hand, ToolTip = new[] { "Small", "Medium", "Large" }[i] };
                b.MouseLeftButtonUp += (o, e) => resize(sz);
                chips[i] = b;
                sizes.Children.Add(b);
            }
            paint();
            DockPanel.SetDock(sizes, System.Windows.Controls.Dock.Left);
            foot.Children.Add(sizes);
            var act = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            if (on)
            {
                var tick = Dropdown.Glyph("\uE73E", 11, Green);
                tick.Margin = new Thickness(0, 0, 6, 0);
                act.Children.Add(tick);
                act.Children.Add(Button("Remove", false, () => ws.Set(k, false)));
            }
            else act.Children.Add(Button("+ Add", true, () => ws.Place(k, null, tall())));
            foot.Children.Add(act);

            var name = Dropdown.Text(k.Name, 12.5, Theme.Primary, true);
            name.Margin = new Thickness(2, 6, 0, 0);
            var box = new DockPanel(); // the preview on top; name and buttons at the bottom, level across a row
            DockPanel.SetDock(foot, System.Windows.Controls.Dock.Bottom);
            DockPanel.SetDock(name, System.Windows.Controls.Dock.Bottom);
            box.Children.Add(foot);
            box.Children.Add(name);
            box.Children.Add(stage);
            return new Border { CornerRadius = new CornerRadius(14), Background = Theme.Fill, Padding = new Thickness(10), Margin = new Thickness(4), Child = box, Tag = k.Key };
        }

        // A still picture of the preview as it looks now (made once, before the animation starts)
        static Image Snapshot(FrameworkElement card, Size size, double dpi)
        {
            double w = size.Width * Scale, h = size.Height * Scale;
            var dv = new DrawingVisual();
            using (DrawingContext dc = dv.RenderOpen()) dc.DrawRectangle(new VisualBrush(card) { Stretch = Stretch.Fill }, null, new Rect(0, 0, w, h));
            var bmp = new RenderTargetBitmap(Math.Max(1, (int)Math.Ceiling(w * dpi)), Math.Max(1, (int)Math.Ceiling(h * dpi)), 96 * dpi, 96 * dpi, PixelFormats.Pbgra32);
            bmp.Render(dv);
            bmp.Freeze();
            return new Image { Source = bmp, Width = w, Height = h, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top, IsHitTestVisible = false, RenderTransformOrigin = new Point(0.5, 0) };
        }

        static void Morph(Grid holder, FrameworkElement card, Size old, Image ghost)
        {
            if (ghost == null) return;
            double nw = card.ActualWidth, nh = card.ActualHeight;
            int ms = Motion.Ms("widgets", 340);
            var ease = Motion.Smooth(ms);
            var to = new Rect(0, 0, nw, nh);
            var clip = new RectangleGeometry(new Rect((nw - old.Width) / 2, 0, old.Width, old.Height), 22, 22);
            card.Clip = clip;
            var a = new RectAnimation(clip.Rect, to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
            a.Completed += (s, e) => { if (card.Clip == clip) card.Clip = null; };
            holder.Children.Add(ghost);
            double k = old.Width > 0 ? nw / old.Width : 1;
            var grow = new ScaleTransform();
            ghost.RenderTransform = grow;
            var sa = new DoubleAnimation(1, k, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ease };
            var fade = new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(ms * 0.6)) { EasingFunction = Motion.Decelerate };
            fade.Completed += (s, e) => holder.Children.Remove(ghost);
            Flip.SecondTick(() => // (from the 2nd frame: the 1st draws the new size)
            {
                clip.BeginAnimation(RectangleGeometry.RectProperty, a);
                grow.BeginAnimation(ScaleTransform.ScaleXProperty, sa);
                grow.BeginAnimation(ScaleTransform.ScaleYProperty, sa);
                ghost.BeginAnimation(UIElement.OpacityProperty, fade);
            });
        }

        // FLIP for the previews (keyed by their widget): tiles glide to their new places, new ones grow in
        static IEnumerable<FrameworkElement> Tiles() { return shownGrid.Children.OfType<FrameworkElement>().Where(t => t.Tag is string); }
        static Dictionary<object, Point> Places() { return shownGrid == null ? new Dictionary<object, Point>() : Flip.Places(shownGrid, Tiles()); }
        static void Glide(Dictionary<object, Point> before)
        {
            if (before == null || shownGrid == null || !Motion.On("widgets")) return;
            Flip.Glide(shownGrid, Tiles(), before, Motion.Ms("widgets", 380), true);
        }

        // Drag a preview out and let go over the desktop (or a widget): the widget goes there. WPF's drag, ended by
        // the release itself (the desktop isn't a WPF drop target): the cursor's place on release decides
        static void Draggable(Border stage, Dropdown d, Widgets ws, Widgets.Kind k, Func<double> tall)
        {
            Point down = new Point();
            bool armed = false;
            stage.MouseLeftButtonDown += (s, e) => { down = e.GetPosition(stage); armed = true; };
            stage.MouseLeftButtonUp += (s, e) => armed = false;
            stage.MouseMove += (s, e) =>
            {
                if (!armed || e.LeftButton != MouseButtonState.Pressed) { armed = false; return; }
                Vector moved = e.GetPosition(stage) - down;
                if (Math.Abs(moved.X) < 6 && Math.Abs(moved.Y) < 6) return;
                armed = false;
                bool dropped = false;
                QueryContinueDragEventHandler q = (o, x) =>
                {
                    if (x.EscapePressed) { x.Action = DragAction.Cancel; x.Handled = true; }
                    else if ((x.KeyStates & DragDropKeyStates.LeftMouseButton) == 0) { dropped = true; x.Action = DragAction.Cancel; x.Handled = true; }
                };
                GiveFeedbackEventHandler f = (o, x) => { x.UseDefaultCursors = false; Mouse.SetCursor(Cursors.SizeAll); x.Handled = true; };
                stage.QueryContinueDrag += q;
                stage.GiveFeedback += f;
                stage.Opacity = 0.4;
                try { DragDrop.DoDragDrop(stage, "glass-widget:" + k.Key, DragDropEffects.Move); }
                catch (Exception ex) { Log.Write(ex); }
                finally { stage.QueryContinueDrag -= q; stage.GiveFeedback -= f; stage.Opacity = 1; }
                POINT p;
                if (!dropped || !Native.GetCursorPos(out p) || !OnDesktop(p, d, ws)) return;
                ws.Place(k, new Point(p.X / d.Dpi, p.Y / d.Dpi), tall());
            };
        }

        [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);

        // The point is on the desktop (its icons' window) or on one of the widgets, not on the gallery or an app
        static bool OnDesktop(POINT p, Dropdown d, Widgets ws)
        {
            IntPtr h = GetAncestor(Native.WindowFromPoint(p), 2); // GA_ROOT
            if (h == IntPtr.Zero || h == d.Handle) return false;
            string cls = Native.ClassOf(h);
            return cls == "Progman" || cls == "WorkerW" || ws.All.Any(x => x.Handle == h);
        }

        // The Search box: filters the previews by name as you type
        static FrameworkElement Search(Action changed)
        {
            var box = new TextBox { Text = query, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, CaretBrush = Theme.Primary, Background = Brushes.Transparent, BorderThickness = new Thickness(0), VerticalAlignment = VerticalAlignment.Center, MaxLength = 40 };
            var hint = Dropdown.Text("Search", 12.5, Theme.Secondary, false);
            hint.IsHitTestVisible = false;
            hint.Visibility = query.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            box.TextChanged += (s, e) => { query = box.Text.Trim(); hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed; changed(); };
            var field = new Grid();
            field.Children.Add(hint);
            field.Children.Add(box);
            var glyph = Dropdown.Glyph("\uE721", 11, Theme.Secondary);
            glyph.Margin = new Thickness(0, 0, 6, 0);
            DockPanel.SetDock(glyph, System.Windows.Controls.Dock.Left);
            var row = new DockPanel();
            row.Children.Add(glyph);
            row.Children.Add(field);
            return new Border { Width = 180, CornerRadius = new CornerRadius(8), Background = Theme.Fill, Padding = new Thickness(8, 3, 8, 4), Margin = new Thickness(0, 0, 8, 0), Child = row, VerticalAlignment = VerticalAlignment.Center };
        }

        // A small rounded button; lit: the main action ("+ Add", "Done")
        static Border Button(string text, bool lit, Action click)
        {
            var t = Dropdown.Text(text, 12, lit ? Theme.OnInk : Theme.Primary, true);
            var b = new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(10, 3, 10, 4), Child = t, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
            if (lit) b.Background = Theme.OnFill; else Theme.Hover(b, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { click(); } catch (Exception ex) { Log.Write(ex); } };
            return b;
        }
    }

    // ---------------------------------------------------------------- ASUS firmware sensors (read-only)

    public static class Atk
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr sec, uint mode, uint flags, IntPtr template);
        [DllImport("kernel32.dll")] static extern bool DeviceIoControl(IntPtr h, uint code, byte[] inBuf, int inSize, byte[] outBuf, int outSize, ref uint returned, IntPtr overlapped);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
        const uint Dsts = 0x53545344; // "read a device status", the same call G-Helper and ModePicker use

        static int Get(uint device)
        {
            IntPtr h = CreateFile(@"\\.\ATKACPI", 0xC0000000, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
            if (h == new IntPtr(-1)) return int.MinValue;
            try
            {
                var input = new byte[16];
                BitConverter.GetBytes(Dsts).CopyTo(input, 0);
                BitConverter.GetBytes(8u).CopyTo(input, 4);
                BitConverter.GetBytes(device).CopyTo(input, 8);
                var output = new byte[16];
                uint got = 0;
                return DeviceIoControl(h, 0x0022240C, input, 16, output, 16, ref got, IntPtr.Zero) ? BitConverter.ToInt32(output, 0) : int.MinValue;
            }
            finally { CloseHandle(h); }
        }

        // °C, or -1 (the RTX reads 0 while it's switched off in Eco)
        public static int Temp(bool gpu)
        {
            int r = Get(gpu ? 0x00120097u : 0x00120094u);
            if (r == int.MinValue) return -1;
            r -= 65536;
            return r > 0 && r < 125 ? r : -1;
        }

        // RPM, or -1
        public static int Fan(bool gpu)
        {
            int r = Get(gpu ? 0x00110014u : 0x00110013u);
            if (r == int.MinValue) return -1;
            if (r < 0) r += 65536;
            r &= 0xFFFF;
            return r > 0 && r <= 100 ? r * 100 : r == 0 ? 0 : -1;
        }
    }

    // ---------------------------------------------------------------- System

    public class SystemWidget : WidgetWindow
    {
        public override string Key { get { return "system"; } }
        protected override void OnClick() { Catalog.Open("taskmgr.exe"); }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };

        public SystemWidget()
        {
            IconColors.Changed += Build; Unhook(() => IconColors.Changed -= Build);
            tick.Tick += (s, e) => { if (Body.IsVisible) Build(); }; // (Body: also while it's lent to the gallery's preview)
            tick.Start();
            Build();
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("System"));
            int ct = Atk.Temp(false), gt = Atk.Temp(true), cf = Atk.Fan(false), gf = Atk.Fan(true);
            var ci = new Microsoft.VisualBasic.Devices.ComputerInfo();
            double ram = 1 - (double)ci.AvailablePhysicalMemory / ci.TotalPhysicalMemory;
            var grid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 2 };
            // each with its icon: green, amber, then red as it runs hot or full (Settings > General "Icon Colours")
            bool tint = IconColors.On("system");
            string mode = StatusMenus.PowerMode();
            Color? modeColor = IconColors.Mode(mode);
            grid.Children.Add(Stat("\uE950", tint && ct > 0 ? IconColors.Load((ct - 30) / 70.0) : (Color?)null, "CPU", ct > 0 ? ct + "°" : "—", cf >= 0 ? cf + " rpm" : ""));
            grid.Children.Add(Stat("\uEEA1", tint && gt > 0 ? IconColors.Load((gt - 30) / 70.0) : (Color?)null, "GPU", gt > 0 ? gt + "°" : "Off", gf >= 0 ? gf + " rpm" : ""));
            grid.Children.Add(Stat("\uE964", tint ? IconColors.Load(ram) : (Color?)null, "Memory", (int)Math.Round(ram * 100) + "%", (ci.TotalPhysicalMemory / 1073741824.0).ToString("0") + " GB"));
            grid.Children.Add(Stat(mode != null ? StatusMenus.ModeGlyph(mode) : "\uE713", tint ? modeColor : null, "Mode", mode ?? "—", "G-Helper"));
            Body.Children.Add(grid);
        }

        static FrameworkElement Stat(string glyph, Color? color, string label, string value, string sub)
        {
            var col = new StackPanel { Margin = new Thickness(0, 0, 8, 10) };
            var head = new StackPanel { Orientation = Orientation.Horizontal };
            var icon = Glyph(glyph, 11.5, color.HasValue ? IconColors.Brush(color.Value) : Theme.Secondary);
            icon.Margin = new Thickness(0, 0, 5, 0);
            head.Children.Add(icon);
            head.Children.Add(Text(label, 11.5, Theme.Secondary, FontWeights.SemiBold));
            col.Children.Add(head);
            col.Children.Add(Text(value, 22, Theme.Primary, FontWeights.Light));
            if (sub.Length > 0) col.Children.Add(Text(sub, 11.5, Theme.Secondary, FontWeights.Normal));
            return col;
        }
    }

    // ---------------------------------------------------------------- Screen Time

    // Counts how long each app is in front today (not while locked or idle 5+ minutes). Kept in glass-settings as
    // "date|app*seconds|…", today only.
    public static class ScreenTime
    {
        static string current;
        static DateTime since = DateTime.UtcNow;
        static bool locked;
        static Dictionary<string, double> today;
        static string day;

        public static void Start()
        {
            Load();
            Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) Switch(NameOf(h)); };
            Microsoft.Win32.SystemEvents.SessionSwitch += (s, e) =>
            {
                if (e.Reason == Microsoft.Win32.SessionSwitchReason.SessionLock) { Count(); locked = true; Save(); }
                else if (e.Reason == Microsoft.Win32.SessionSwitchReason.SessionUnlock) { locked = false; since = DateTime.UtcNow; }
            };
            // Counted every minute, saved every 10 (each save rewrites the settings file and waits for the disk, on the UI thread)
            var t = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
            int minutes = 0;
            t.Tick += (s, e) => { Count(); if (++minutes % 10 == 0) Save(); };
            t.Start();
            Microsoft.Win32.SystemEvents.SessionEnding += (s, e) => Flush();
            Switch(NameOf(Native.GetForegroundWindow()));
        }

        // Adds the time since the last check to the app in front (idle time beyond 5 minutes isn't counted)
        static void Count()
        {
            DateTime now = DateTime.UtcNow;
            double secs = (now - since).TotalSeconds, idle = Native.IdleSeconds();
            since = now;
            if (locked || current == null || !Settings.On("screen_time", true)) return; // (switched off in Settings: not counted)
            if (idle > 300) secs = Math.Max(0, secs - (idle - 300));
            if (day != DateTime.Today.ToString("yyyy-MM-dd")) { today = new Dictionary<string, double>(); day = DateTime.Today.ToString("yyyy-MM-dd"); }
            double had;
            today.TryGetValue(current, out had);
            today[current] = had + secs;
        }

        static void Switch(string app) { Count(); if (app != null) current = app; }

        public static List<KeyValuePair<string, double>> Top(int n)
        {
            if (today == null) Load(); // (not started yet)
            Count();
            return today.Where(k => k.Value >= 60).OrderByDescending(k => k.Value).Take(n).ToList();
        }

        public static double Total { get { return today == null ? 0 : today.Values.Sum(); } }

        static string NameOf(IntPtr h)
        {
            int pid;
            Native.GetWindowThreadProcessId(h, out pid);
            if (pid == Native.Pid) return null; // Glass itself: keep counting the app under it
            string cls = Native.ClassOf(h), exe = Native.ProcessPath(pid);
            if (cls == "Progman" || cls == "WorkerW" || cls == "LockScreenInputOcclusionFrame") return "Desktop";
            AppEntry a = Catalog.Find(exe, Native.WindowAumid(h) ?? Native.ProcessAumid(pid));
            if (a != null) return a.Name;
            try { string d = System.Diagnostics.FileVersionInfo.GetVersionInfo(exe).FileDescription; if (!string.IsNullOrWhiteSpace(d)) return d.Trim(); } catch { }
            return exe != null ? System.IO.Path.GetFileNameWithoutExtension(exe) : null;
        }

        static void Load()
        {
            today = new Dictionary<string, double>();
            day = DateTime.Today.ToString("yyyy-MM-dd");
            string[] parts = Settings.Get("screentime", "").Split('|');
            if (parts.Length == 0 || parts[0] != day) return;
            foreach (string p in parts.Skip(1))
            {
                int i = p.LastIndexOf('*'); double v;
                if (i > 0 && double.TryParse(p.Substring(i + 1), NumberStyles.Float, CultureInfo.InvariantCulture, out v)) today[p.Substring(0, i)] = v;
            }
        }

        // Quit, sign out: the minutes since the last save
        public static void Flush() { if (today == null) return; Count(); Save(); }

        static void Save()
        {
            Settings.Set("screentime", day + "|" + string.Join("|", today.OrderByDescending(k => k.Value).Take(30)
                .Select(k => k.Key.Replace("|", "").Replace("*", "") + "*" + ((int)k.Value).ToString(CultureInfo.InvariantCulture))));
        }

        public static string Span(double secs) { var t = TimeSpan.FromSeconds(secs); return t.TotalHours >= 1 ? (int)t.TotalHours + " h " + t.Minutes + " min" : Math.Max(1, t.Minutes) + " min"; }
    }

    public class ScreenTimeWidget : WidgetWindow
    {
        public override string Key { get { return "screentime"; } }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
        static readonly Brush Bar = Freeze(new SolidColorBrush(Color.FromRgb(10, 132, 255)));

        public ScreenTimeWidget()
        {
            IconColors.Changed += Build; Unhook(() => IconColors.Changed -= Build);
            tick.Tick += (s, e) => { if (Body.IsVisible) Build(); }; // (Body: also while it's lent to the gallery's preview)
            tick.Start();
            Build();
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("Screen Time"));
            List<KeyValuePair<string, double>> top = ScreenTime.Top(5);
            var total = Text(ScreenTime.Span(ScreenTime.Total), 24, Theme.Primary, FontWeights.Light);
            total.Margin = new Thickness(0, -4, 0, 8);
            Body.Children.Add(total);
            double most = top.Count > 0 ? top[0].Value : 1;
            foreach (var k in top)
            {
                var row = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                var t = Text(ScreenTime.Span(k.Value), 11.5, Theme.Secondary, FontWeights.Normal);
                DockPanel.SetDock(t, System.Windows.Controls.Dock.Right);
                row.Children.Add(t);
                // the app's icon, and its bar in the app's colour (Settings > General "Icon Colours")
                Brush bar = Bar;
                if (IconColors.On("screen_time"))
                {
                    AppEntry app = Catalog.Apps.FirstOrDefault(a => a.Name == k.Key);
                    ImageSource img = null;
                    try { img = app != null ? Icons.Get(app.Parsing, 32) : null; } catch (Exception ex) { Log.Write("screen time icon: " + ex.GetType().Name); } // (the type only: the message can hold a path)
                    if (img != null)
                    {
                        var pic = new Image { Source = img, Width = 20, Height = 20, Margin = new Thickness(0, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
                        DockPanel.SetDock(pic, System.Windows.Controls.Dock.Left);
                        row.Children.Add(pic);
                        Color? c = NowBar.AppColor(app.Parsing);
                        if (c.HasValue) bar = IconColors.Brush(c.Value);
                    }
                }
                var col = new StackPanel();
                col.Children.Add(Text(k.Key, 12.5, Theme.Primary, FontWeights.Normal));
                col.Children.Add(new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = bar, HorizontalAlignment = HorizontalAlignment.Left, Width = Math.Max(4, (Width - 2 * Shadow - 148) * k.Value / most), Margin = new Thickness(0, 3, 0, 0) });
                row.Children.Add(col);
                Body.Children.Add(row);
            }
            if (top.Count == 0) Body.Children.Add(Text("Counting from now", 12.5, Theme.Secondary, FontWeights.Normal));
        }
    }

    // ---------------------------------------------------------------- World Clock

    public class WorldClockWidget : WidgetWindow
    {
        public override string Key { get { return "worldclock"; } }
        readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
        // Cities you can add (Windows time zone ids)
        static readonly string[,] Cities =
        {
            { "Dubai", "Arabian Standard Time" }, { "London", "GMT Standard Time" }, { "New York", "Eastern Standard Time" },
            { "Los Angeles", "Pacific Standard Time" }, { "Chicago", "Central Standard Time" }, { "Toronto", "Eastern Standard Time" },
            { "Riyadh", "Arab Standard Time" }, { "Istanbul", "Turkey Standard Time" }, { "Paris", "Romance Standard Time" },
            { "Berlin", "W. Europe Standard Time" }, { "Delhi", "India Standard Time" }, { "Singapore", "Singapore Standard Time" },
            { "Tokyo", "Tokyo Standard Time" }, { "Sydney", "AUS Eastern Standard Time" }, { "Beijing", "China Standard Time" }, { "Karachi", "Pakistan Standard Time" },
        };

        public WorldClockWidget()
        {
            IconColors.Changed += Build; Unhook(() => IconColors.Changed -= Build);
            tick.Tick += (s, e) => Build();
            tick.Start();
            Build();
        }

        internal static List<string> Chosen() { return Settings.Get("world_cities", "Dubai").Split('|').Where(c => c.Length > 0).ToList(); }

        internal static string Zone(string city)
        {
            for (int i = 0; i < Cities.GetLength(0); i++) if (Cities[i, 0] == city) return Cities[i, 1];
            return null;
        }

        void Build()
        {
            Body.Children.Clear();
            Body.Children.Add(Header("World Clock"));
            foreach (string city in Chosen())
            {
                TimeZoneInfo z;
                try { z = TimeZoneInfo.FindSystemTimeZoneById(Zone(city)); } catch { continue; }
                DateTime there = TimeZoneInfo.ConvertTime(DateTime.Now, z);
                double diff = Math.Round((there - DateTime.Now).TotalHours * 2) / 2;
                string day = there.Date == DateTime.Today ? "Today" : there.Date > DateTime.Today ? "Tomorrow" : "Yesterday";
                var row = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                var time = Text(there.ToString("t", CultureInfo.CurrentCulture), 22, Theme.Primary, FontWeights.Light);
                DockPanel.SetDock(time, System.Windows.Controls.Dock.Right);
                row.Children.Add(time);
                if (IconColors.On("world_clock")) // a sun or a moon: day or night there (7:00 to 19:00 counts as day)
                {
                    bool light = there.Hour >= 7 && there.Hour < 19;
                    var sky = Glyph(light ? "\uE706" : "\uE708", 16, IconColors.Brush(light ? IconColors.Yellow : IconColors.Indigo));
                    sky.Margin = new Thickness(0, 0, 10, 0);
                    DockPanel.SetDock(sky, System.Windows.Controls.Dock.Left);
                    row.Children.Add(sky);
                }
                var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                col.Children.Add(Text(city, 13.5, Theme.Primary, FontWeights.SemiBold));
                col.Children.Add(Text(day + ", " + (diff >= 0 ? "+" : "") + diff + " h", 11.5, Theme.Secondary, FontWeights.Normal));
                row.Children.Add(col);
                Body.Children.Add(row);
            }
        }

        protected override List<GlassMenu.Row> MenuRows()
        {
            var rows = new List<GlassMenu.Row>();
            List<string> chosen = Chosen();
            rows.Add(new GlassMenu.Row("Add City…", () =>
            {
                var add = new List<GlassMenu.Row>();
                for (int i = 0; i < Cities.GetLength(0); i++)
                {
                    string c = Cities[i, 0];
                    if (!chosen.Contains(c)) add.Add(new GlassMenu.Row(c, () => { Settings.Set("world_cities", string.Join("|", chosen.Concat(new[] { c }))); Build(); }));
                }
                MenuAtCursor(add);
            }));
            foreach (string c in chosen)
            {
                string city = c;
                rows.Add(new GlassMenu.Row("Remove " + city, () => { Settings.Set("world_cities", string.Join("|", chosen.Where(x => x != city))); Build(); }));
            }
            return rows;
        }
    }
}
