// Control Center, the owner's approved layout (12-12): connectivity 2x2 + Focus / Power mode, Studio Effects, Live Captions
// and Camera, the sliders, five small round buttons, Now Playing, and "Edit Controls" (reorder by dragging, small or wide,
// add or remove from a shelf; saved as cc_layout).
// Smooth by design: a tile unfolds in place (no second menu); the panel is rebuilt once, then everything that moved glides
// back from where it was (FLIP: a translate per tile), new content fades and scales in ("menus" look), and the glass and
// its clip spring to the new height (Dropdown.ShapeTo). Every frame only sets transforms, opacity, a clip and a shader
// value; the per-frame hooks are removed when the spring ends, so a closed or resting panel costs no CPU.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;

namespace Glass
{
    // The tiles' order and sizes (pure: Check)
    public static class CcLayout
    {
        public const string Default = "conn:s,focus:s,power:s,studio:w,captions:s,camera:s,display:w,sound:w,glass:w,buttons:w,media:w";
        public static readonly string[] All = { "conn", "focus", "power", "studio", "captions", "camera", "display", "sound", "glass", "buttons", "media", "nightlight", "saver", "nearby", "battery" };
        static readonly string[] OnlyWide = { "buttons", "media" }, OnlySmall = { "conn" };
        public static bool Sizable(string id) { return !OnlyWide.Contains(id) && !OnlySmall.Contains(id); }
        public static int Units(string id) { return id == "conn" ? 2 : 1; } // (the 2x2 tile is as tall as two small tiles stacked)

        public static List<KeyValuePair<string, bool>> Parse(string s) // id, wide
        {
            var list = new List<KeyValuePair<string, bool>>();
            foreach (string part in (s ?? "").Split(','))
            {
                string[] kv = part.Split(':');
                string id = kv[0].Trim();
                if (Array.IndexOf(All, id) < 0 || list.Any(p => p.Key == id)) continue;
                bool wide = OnlyWide.Contains(id) || (!OnlySmall.Contains(id) && kv.Length > 1 && kv[1].Trim() == "w");
                list.Add(new KeyValuePair<string, bool>(id, wide));
            }
            return list;
        }

        public static string Text(List<KeyValuePair<string, bool>> l) { return string.Join(",", l.Select(p => p.Key + (p.Value ? ":w" : ":s"))); }

        // shortcut: an emptied layout comes back as the default (a Control Center with nothing in it can't be edited again)
        public static List<KeyValuePair<string, bool>> Load() { var l = Parse(Settings.Get("cc_layout", Default)); return l.Count > 0 ? l : Parse(Default); }
        public static void Save(List<KeyValuePair<string, bool>> l) { Settings.Set("cc_layout", Text(l)); }

        // Rows: a wide tile alone, or two columns of small tiles; a tall tile on one side takes small ones stacked on the other
        public class Row { public bool Wide; public List<string> Left = new List<string>(), Right = new List<string>(); }
        public static List<Row> Pack(List<KeyValuePair<string, bool>> items)
        {
            var rows = new List<Row>();
            int i = 0;
            while (i < items.Count)
            {
                var r = new Row();
                rows.Add(r);
                r.Left.Add(items[i].Key);
                if (items[i++].Value) { r.Wide = true; continue; }
                int h = Units(r.Left[0]), lh = h, rh = 0;
                while (i < items.Count && !items[i].Value && (r.Right.Count == 0 || rh + Units(items[i].Key) <= h)) { rh += Units(items[i].Key); r.Right.Add(items[i++].Key); h = Math.Max(h, rh); }
                while (i < items.Count && !items[i].Value && lh + Units(items[i].Key) <= h) { lh += Units(items[i].Key); r.Left.Add(items[i++].Key); }
            }
            return rows;
        }

        // For Shots' self-check list
        public static string CheckLine() { string e = Check(); return e == null ? "PASS control center: layout parse/pack, RTX labels, power rows show names, Studio Effects bytes, Bluetooth address" : "FAIL control center: " + e; }

        public static string Check()
        {
            // the RTX labels match ModePicker's SwitchMode: Silent and Max Battery off, Balanced and Turbo on, other custom modes none
            if (StatusMenus.Gpu(2, "Silent") != "RTX off" || StatusMenus.Gpu(0, "Gaming") != "RTX on" || StatusMenus.Gpu(1, "Turbo") != "RTX on"
                || StatusMenus.Gpu(3, "Max Battery") != "RTX off" || StatusMenus.Gpu(4, "Work") != null || StatusMenus.ModeDetail(2, "Silent", true) != "RTX off  \u2713")
                return "power modes: RTX labels";
            // each plan row shows its icon and its name beside the RTX label, in the narrowest place it can be (a small column)
            foreach (KeyValuePair<string, int> m in StatusMenus.PowerModes())
                foreach (double w in new[] { 160.0, 324.0 })
                {
                    var row = Dropdown.Row(StatusMenus.ModeGlyph(m.Key), m.Key, StatusMenus.ModeDetail(m.Value, m.Key, true), true, null);
                    row.Measure(new Size(w, double.PositiveInfinity)); row.Arrange(new Rect(0, 0, w, row.DesiredSize.Height));
                    var panel = (Panel)row.Child;
                    var name = panel.Children.OfType<TextBlock>().LastOrDefault(); // (the name fills what's left: it's added last)
                    var ink = name == null ? null : name.Foreground as SolidColorBrush;
                    if (name == null || name.Text != m.Key || name.ActualWidth < 20 || ink == null || ink.Color.A < 128 || !(panel.Children[0] is Grid))
                        return "power modes: the " + m.Key + " row hides its name at " + w + " px";
                }
            if (Text(Parse(Default)) != Default) return "cc layout: default doesn't round-trip";
            var rows = Pack(Parse(Default));
            if (rows.Count != 8 || rows[0].Wide || string.Join("+", rows[0].Left) != "conn" || string.Join("+", rows[0].Right) != "focus+power"
                || !rows[1].Wide || rows[1].Left[0] != "studio" || string.Join("+", rows[2].Left.Concat(rows[2].Right)) != "captions+camera" || !rows[7].Wide)
                return "cc layout: default packing";
            rows = Pack(Parse("focus:s,conn:s,power:s"));
            if (rows.Count != 1 || string.Join("+", rows[0].Left) != "focus+power" || string.Join("+", rows[0].Right) != "conn") return "cc layout: tall tile on the right";
            var odd = Parse("bogus,conn:w,conn:s,media:s,captions:w");
            if (Text(odd) != "conn:s,media:w,captions:w") return "cc layout: sizes not clamped (" + Text(odd) + ")";
            rows = Pack(Parse("captions:s,display:w,camera:s"));
            if (rows.Count != 3 || rows[0].Right.Count != 0) return "cc layout: a wide tile must break the row";
            return StudioEffects.Check() ?? BtConnect.Check() ?? StatusMenus.Check();
        }
    }

    public static class ControlCenter
    {
        const double Width = 340, Gap = 8;
        static string open;     // what's unfolded in place: a tile id, "wifi" / "bt" (connectivity), "b:<button>" (round buttons)
        static bool editing, studioRead, brightRead;
        static int brightness = -1; // the last read (WMI is slow: once per opening); -1 = not yet, -2 = no brightness control
        static PillSlider display;
        static readonly List<FrameworkElement> placed = new List<FrameworkElement>();   // this build's tiles (Tag = id)
        static readonly List<FrameworkElement> unfolded = new List<FrameworkElement>(); // this build's in-place views

        public static void Toggle() { OpenFrom(Rect.Empty); }

        // Grows out of a shape on screen (screen DIPs: the menu bar's right island) and shrinks back into it on close;
        // Rect.Empty: the usual opening. Clicking the island again closes it (the same toggle)
        public static void OpenFrom(Rect from)
        {
            Prefetch(); // A first click can beat the shell's idle spare timer.
            open = null; editing = false; studioRead = brightRead = false;
            Dropdown.Toggle("cc", null, Width, Fill, from);
        }

        // (MenuCheck: Control Center with one tile unfolded, or none)
        internal static void FillOpen(Dropdown d, string key) { string was = open; open = key; try { Fill(d); } finally { open = was; } }

        static void Fill(Dropdown d)
        {
            placed.Clear(); unfolded.Clear(); extras.Clear(); display = null; shownIn = d;
            // (an opening shows the last values at once and reads them again off the UI thread: Fresh. Reading them here held the UI
            // thread ~40-110 ms on every opening and every refresh after a switch; a fold, unfold or edit rebuild doesn't read)
            if (!keepReads) { int run = ++checks; openedAt = Stopwatch.StartNew(); d.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => Fresh(d, run, 0))); }
            keepReads = false;
            Radios.Load();
            if (open != "wifi") StatusMenus.StopLive(null, null);
            if (open != "bt") BtConnect.Stop();
            // (read off the UI thread once per opening; the panel shows the last known state meanwhile and redraws only if it differed)
            var items = CcLayout.Load();
            int opening = d.Opening;
            if (!studioRead && items.Any(p => p.Key == "studio")) // (only with the Studio Effects tile in the layout)
            {
                studioRead = true;
                string was = StudioSnap();
                StudioEffects.Refresh(() => { if (d.Still(opening) && StudioSnap() != was) Redraw(d, checks); });
            }
            if (!brightRead)
            {
                brightRead = true;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    int b = Brightness.Get();
                    d.Dispatcher.BeginInvoke(new Action(() => { if (shownIn != d || !d.Still(opening)) return; brightness = b < 0 ? -2 : b; if (display != null) { display.IsEnabled = b >= 0; if (b >= 0) display.Set(b / 100.0, false); } }));
                });
            }
            Unhook(null, null);
            d.Closed -= Unhook; d.Closed += Unhook;
            if (!editing && !Media.Has) items = items.Where(p => p.Key != "media").ToList();
            foreach (CcLayout.Row r in CcLayout.Pack(items)) d.Add(RowOf(d, r));
            if (editing) Shelf(d, items);
            else
            {
                var edit = Mover(Pill("Edit Controls", false, () => Change(d, () => { editing = true; open = null; })), "~edit");
                edit.HorizontalAlignment = HorizontalAlignment.Center;
                d.Add(edit); // (no margin below: it ends 10 px from the glass, the tiles start 8 from the top, MenuCheck)
            }
        }

        // ---------------------------------------------------------- rows and tiles

        static FrameworkElement RowOf(Dropdown d, CcLayout.Row r)
        {
            var stack = new StackPanel { Margin = new Thickness(0, 0, 0, Gap) };
            if (r.Wide) { stack.Children.Add(Place(d, r.Left[0], true)); return stack; }
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Gap) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            var left = Column(d, r.Left);
            var right = Column(d, r.Right);
            Grid.SetColumn(right, 2);
            g.Children.Add(left);
            g.Children.Add(right);
            stack.Children.Add(g);
            // a small tile's in-place view: full width, right under its row
            string owner = r.Left.Concat(r.Right).FirstOrDefault(id => Owns(id, open));
            FrameworkElement view = owner != null && !editing ? View(d, open) : null;
            if (view != null) { var card = Card(view); card.Margin = new Thickness(0, Gap, 0, 0); unfolded.Add(card); stack.Children.Add(card); }
            return stack;
        }

        static FrameworkElement Column(Dropdown d, List<string> ids)
        {
            var col = new UniformGrid { Columns = 1 }; // (both columns stretch to the row; tiles share their column's height)
            for (int i = 0; i < ids.Count; i++)
            {
                var t = Place(d, ids[i], false);
                if (i < ids.Count - 1) t.Margin = new Thickness(0, 0, 0, Gap);
                col.Children.Add(t);
            }
            return col;
        }

        static bool Owns(string id, string what)
        {
            if (what == null) return false;
            return what == id || (id == "conn" && (what == "wifi" || what == "bt")) || (id == "buttons" && what.StartsWith("b:"));
        }

        // The tile in a wrapper that moves (FLIP, dragging) while its own content keeps its press springs
        static FrameworkElement Place(Dropdown d, string id, bool wide)
        {
            FrameworkElement tile;
            var sw = Stopwatch.StartNew();
            try { tile = Make(d, id, wide); }
            catch (Exception e) { Log.Write(e); tile = Card(Dropdown.Text(Name(id), 12, Theme.Secondary, false)); }
            double was; MakeMs.TryGetValue(id, out was); MakeMs[id] = was + sw.Elapsed.TotalMilliseconds; // (CcPerf)
            var wrap = new Border { Child = tile, Tag = id, RenderTransform = new TranslateTransform(), Background = Brushes.Transparent };
            placed.Add(wrap);
            if (editing) Editable(d, wrap, id, wide);
            return wrap;
        }

        static FrameworkElement Make(Dropdown d, string id, bool wide)
        {
            switch (id)
            {
                case "conn": return Conn(d);
                case "focus":
                {
                    string m = Focus.Mode;
                    return Switch(d, "", "Focus", m == "" ? "Off" : Focus.Name(m), m != "", IconColors.Indigo, wide, null, () => Unfold(d, "focus"), "focus");
                }
                case "power": return Power(d, wide);
                case "studio": return Studio(d, wide);
                case "captions":
                {
                    bool on = Read("captions", () => Toggles.Captions);
                    return Switch(d, "", "Live Captions", on ? "On" : "Off", on, IconColors.Blue, wide, () => { Toggles.FlipCaptions(); Recheck(d, 1500); }, null, null);
                }
                case "camera":
                {
                    bool on = Read("camera", () => Toggles.CameraAllowed);
                    return Switch(d, "", "Camera", on ? "Apps can use it" : "Blocked", on, IconColors.Green, wide, () => { Toggles.FlipCamera(); Recheck(d, 400); }, null, null);
                }
                case "nightlight":
                {
                    bool on = Read("night", () => Toggles.NightLight);
                    return Switch(d, "", "Night Light", on ? "On" : "Off", on, IconColors.Orange, wide, () => { Toggles.FlipNightLight(); Recheck(d, 1200); }, null, null);
                }
                case "saver":
                {
                    bool on = Read("saver", () => Toggles.EnergySaver) || Toggles.EnergySaverWanted;
                    return Switch(d, "", "Energy Saver", Toggles.Plugged && on ? "On battery" : on ? "On" : "Off", on, IconColors.Yellow, wide, () => Toggles.FlipEnergySaver(() => Recheck(d, 1200)), null, null);
                }
                case "nearby":
                {
                    bool on = Read("nearby", () => Toggles.NearbyShare);
                    return Switch(d, "", "Nearby Share", on ? "My devices" : "Off", on, IconColors.Blue, wide, () => { Toggles.FlipNearbyShare(); Recheck(d, 300); }, null, null);
                }
                case "battery":
                {
                    var ps = System.Windows.Forms.SystemInformation.PowerStatus;
                    int pct = (int)Math.Round(ps.BatteryLifePercent * 100);
                    bool plugged = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
                    return Switch(d, "", "Battery", pct + "%" + (plugged ? " · plugged in" : ""), false, null, wide, null, () => { if (MenuBar.Current != null) MenuBar.Current.Open("battery"); }, null);
                }
                case "display": return Display(d);
                case "sound": return Sound(d);
                case "glass":
                {
                    var tint = glassSlider = Slider("");
                    tint.Set(GlassWindow.Tint, false);
                    tint.Changed = GlassWindow.SetTint;
                    return Module("Glass", tint);
                }
                case "buttons": return Buttons(d);
                case "media": return NowPlaying(d);
            }
            return Card(Dropdown.Text(id, 12, Theme.Secondary, false));
        }

        static string Name(string id)
        {
            switch (id)
            {
                case "conn": return "Wi-Fi, Bluetooth, Airplane, Hotspot";
                case "focus": return "Focus";
                case "power": return "Power Mode";
                case "studio": return "Studio Effects";
                case "captions": return "Live Captions";
                case "camera": return "Camera";
                case "display": return "Display";
                case "sound": return "Sound";
                case "glass": return "Glass";
                case "buttons": return "Appearance, Keyboard, Keep Awake…";
                case "media": return "Now Playing";
                case "nightlight": return "Night Light";
                case "saver": return "Energy Saver";
                case "nearby": return "Nearby Share";
                case "battery": return "Battery";
            }
            return id;
        }

        static string Glyph(string id)
        {
            switch (id)
            {
                case "conn": return ""; case "focus": return ""; case "power": return ""; case "studio": return "";
                case "captions": return ""; case "camera": return ""; case "display": return ""; case "sound": return "";
                case "glass": return ""; case "buttons": return ""; case "media": return ""; case "nightlight": return "";
                case "saver": return ""; case "nearby": return ""; case "battery": return "";
            }
            return "";
        }


        // ---- connectivity: four round buttons; the button switches it, the name under it unfolds its list

        static Tuple<string, int> Network()
        {
            int bars;
            string name = Net.Name(out bars);
            return Tuple.Create(name, bars);
        }

        static FrameworkElement Conn(Dropdown d)
        {
            string net = Read("net", Network).Item1;
            var radios = Read("radios", () => Tuple.Create(Radios.On(Radios.Wifi), Radios.On(Radios.Bt)));
            bool wifi = radios.Item1, bt = radios.Item2, plane = Read("plane", () => Toggles.Airplane), spot = Read("spot", () => Toggles.HotspotOn);
            var g = new UniformGrid { Columns = 2, Rows = 2 };
            g.Children.Add(Round("", Radios.Wifi == null ? "No Wi-Fi" : !wifi ? "Wi-Fi" : net ?? "Wi-Fi", wifi, IconColors.Blue,
                () => { Radios.Toggle(Radios.Wifi); Recheck(d, 1200); }, Radios.Wifi == null ? (Action)null : () => Unfold(d, "wifi"), open == "wifi"));
            g.Children.Add(Round("", "Bluetooth", bt, IconColors.Blue,
                () => { Radios.Toggle(Radios.Bt); Recheck(d, 1200); }, Radios.Bt == null ? (Action)null : () => Unfold(d, "bt"), open == "bt"));
            g.Children.Add(Round("", "Airplane", plane, IconColors.Orange, () => { Toggles.FlipAirplane(); Recheck(d, 1200); }, null, false));
            g.Children.Add(Round("", "Hotspot", spot, IconColors.Green, () => Toggles.FlipHotspot(() => Recheck(d, 1200)),
                () => { Dropdown.CloseAll(); Catalog.Open("ms-settings:network-mobilehotspot"); }, false));
            var card = Card(g);
            card.Padding = new Thickness(4, 8, 4, 8);
            return card;
        }

        static FrameworkElement Round(string glyph, string label, bool on, Color tint, Action flip, Action more, bool unfolded)
        {
            var circle = Circle(glyph, 42, on, tint);
            circle.HorizontalAlignment = HorizontalAlignment.Center;
            bool now = on;
            circle.MouseLeftButtonUp += (s, e) => { e.Handled = true; now = !now; Flip(circle, now, tint, label == "Airplane" ? "turn" : "ring"); Run(flip); };
            var name = Dropdown.Text(label, 10.5, Theme.Secondary, false);
            name.MaxWidth = more != null ? 62 : 72;
            var t = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 4, 0, 0) };
            t.Children.Add(name);
            if (more != null) { var c = Dropdown.Chevron("cc:b:" + label, unfolded, 10.5); c.Margin = new Thickness(3, 0, 0, 0); t.Children.Add(c); }
            var stack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            stack.Children.Add(circle);
            stack.Children.Add(t);
            if (more != null) { t.Cursor = Cursors.Hand; t.Background = Brushes.Transparent; t.MouseLeftButtonUp += (s, e) => { e.Handled = true; Run(more); }; }
            return stack;
        }

        // ---- a switch tile: round icon, name, state. click null: the tile unfolds (more) instead of switching
        static FrameworkElement Switch(Dropdown d, string glyph, string name, string state, bool on, Color? tint, bool wide, Action click, Action more, string unfoldId)
        {
            var circle = Circle(glyph, 32, on, tint);
            circle.Margin = new Thickness(0, 0, 8, 0);
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var n = Dropdown.Text(name, 12.5, Theme.Primary, true);
            var st = Dropdown.Text(state, 11, Theme.Secondary, false);
            text.Children.Add(n);
            text.Children.Add(st);
            var dp = new DockPanel();
            DockPanel.SetDock(circle, System.Windows.Controls.Dock.Left);
            dp.Children.Add(circle);
            if (more != null)
            {
                var chev = Dropdown.Chevron("cc:" + (unfoldId ?? name), unfoldId != null && open == unfoldId, 13);
                DockPanel.SetDock(chev, System.Windows.Controls.Dock.Right);
                dp.Children.Add(chev);
            }
            dp.Children.Add(text);
            var stack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            stack.Children.Add(dp);
            var card = Card(stack);
            card.Padding = new Thickness(9, 8, 9, 8);
            Hoverable(card);
            bool now = on;
            card.MouseLeftButtonUp += (s, e) =>
            {
                if (click != null) { now = !now; Flip(circle, now, tint); Run(click); }
                else Run(more);
            };
            if (wide && unfoldId != null && open == unfoldId) { var v = View(d, unfoldId); if (v != null) { unfolded.Add(v); stack.Children.Add(v); } }
            return card;
        }

        // ---- Power mode: Silent / Balanced / Turbo at once (ModePicker's --mode, as the Battery menu does); the name unfolds every plan

        static readonly int[] Slots = { 2, 0, 1 };
        static readonly string[] SlotNames = { "Silent", "Balanced", "Turbo" }, SlotModes = { "Silent", "Gaming", "Turbo" }; // (G-Helper's slot 0 is "Balanced"; ModePicker shows it as Gaming)

        static FrameworkElement Power(Dropdown d, bool wide)
        {
            int active;
            string exe = StatusMenus.PowerTarget(out active);
            string mode = StatusMenus.PowerMode();
            int at = Array.IndexOf(Slots, active);
            string label = at >= 0 ? SlotNames[at] + " · " + StatusMenus.Gpu(Slots[at], SlotModes[at]) : mode ?? "Not found";
            var head = new DockPanel { Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var chev = Dropdown.Chevron("cc:power", open == "power", 13);
            DockPanel.SetDock(chev, System.Windows.Controls.Dock.Right);
            head.Children.Add(chev);
            var name = new StackPanel();
            name.Children.Add(Dropdown.Text("Power", 12.5, Theme.Primary, true));
            name.Children.Add(Dropdown.Text(label, 11, Theme.Secondary, false));
            head.Children.Add(name);
            head.MouseLeftButtonUp += (s, e) => Unfold(d, "power");
            var segs = new UniformGrid { Columns = 3, Margin = new Thickness(0, 6, 0, 0) };
            var pills = new List<Border>();
            for (int i = 0; i < 3; i++)
            {
                int k = i;
                bool on = Slots[i] == active;
                Color? c = IconColors.Mode(SlotModes[i]);
                var content = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
                content.Children.Add(Dropdown.Glyph(StatusMenus.ModeGlyph(SlotModes[i]), 11, on ? SegInk(c) : Theme.Primary));
                if (wide) { var t = Dropdown.Text(SlotNames[i], 11, on ? SegInk(c) : Theme.Primary, on); t.Margin = new Thickness(5, 0, 0, 0); content.Children.Add(t); }
                var seg = new Border { Height = 24, CornerRadius = new CornerRadius(12), Margin = new Thickness(i == 0 ? 0 : 2, 0, i == 2 ? 0 : 2, 0), Background = on ? SegFill(c) : Theme.FillHover, Child = content, Cursor = Cursors.Hand, ToolTip = SlotNames[i] + " · " + StatusMenus.Gpu(Slots[i], SlotModes[i]) };
                Motion.SpringPress(seg);
                pills.Add(seg);
                seg.MouseLeftButtonUp += (s, e) =>
                {
                    e.Handled = true;
                    if (exe == null || Slots[k] == Charge.GHelper("performance_mode")) return;
                    for (int j = 0; j < 3; j++) Seg(pills[j], j == k, IconColors.Mode(SlotModes[j])); // (lit at once; G-Helper confirms a moment later)
                    StatusMenus.SetPowerMode(exe, Slots[k]);
                    Recheck(d, 1500);
                };
                segs.Children.Add(seg);
            }
            var stack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            stack.Children.Add(head);
            stack.Children.Add(segs);
            if (wide && open == "power") { var v = View(d, "power"); if (v != null) { unfolded.Add(v); stack.Children.Add(v); } }
            var card = Card(stack);
            card.Padding = new Thickness(10, 8, 10, 9);
            return card;
        }

        static Brush SegFill(Color? c) { return c.HasValue && IconColors.On("control_center") ? IconColors.Brush(c.Value) : Theme.OnFill; }
        static Brush SegInk(Color? c) { return c.HasValue && IconColors.On("control_center") ? (c.Value == IconColors.Yellow ? Brushes.Black : Brushes.White) : Theme.OnInk; }
        static void Seg(Border b, bool on, Color? c)
        {
            b.Background = on ? SegFill(c) : Theme.FillHover;
            foreach (UIElement x in ((Panel)b.Child).Children) { var t = x as TextBlock; if (t != null) t.Foreground = on ? SegInk(c) : Theme.Primary; }
        }

        // ---- Studio Effects: glows while any is on; unfolds into five pills

        static FrameworkElement Studio(Dropdown d, bool wide)
        {
            bool any = StudioEffects.Any;
            var on = Enumerable.Range(0, 4).Where(StudioEffects.On).Select(i => StudioEffects.Names[i]).ToList();
            string state = StudioEffects.Missing ? "No Studio Effects camera" : on.Count == 0 ? "Off" : on.Count == 1 ? on[0] : on.Count + " on";
            var tile = (Border)Switch(d, "", "Studio Effects", state, any, IconColors.Teal, wide, null,
                StudioEffects.Missing ? (Action)(() => { Dropdown.CloseAll(); Catalog.Open("ms-settings:camera"); }) : () => Unfold(d, "studio"), "studio");
            if (!any) return tile;
            // the glow: a soft accent rim and a wider faint one outside it (plain strokes: no blur effect to redraw)
            tile.BorderBrush = IconColors.Brush(Color.FromArgb(200, 10, 132, 255));
            tile.BorderThickness = new Thickness(1.5);
            var halo = new Border { CornerRadius = new CornerRadius(21), BorderThickness = new Thickness(3), BorderBrush = IconColors.Brush(Color.FromArgb(60, 10, 132, 255)), Margin = new Thickness(-3), IsHitTestVisible = false };
            var g = new Grid();
            g.Children.Add(halo);
            g.Children.Add(tile);
            return g;
        }

        static FrameworkElement StudioPills(Dropdown d)
        {
            var wrap = new UniformGrid { Columns = 2, Margin = new Thickness(-3, 8, -3, 0) }; // (equal pills, two a row: a wrap left them ragged)
            for (int i = 0; i < 5; i++)
            {
                int k = i;
                bool on = k < 4 && StudioEffects.On(k);
                var pill = Pill(StudioEffects.Names[k] + (k == 4 ? " ↗" : ""), on, null);
                pill.Margin = new Thickness(3, 0, 3, 6);
                if (k == 4) pill.ToolTip = "A microphone effect: opens its Settings page";
                pill.MouseLeftButtonUp += (s, e) =>
                {
                    e.Handled = true;
                    if (k == 4) { Dropdown.CloseAll(); Catalog.Open("ms-settings:sound"); return; }
                    bool to = !StudioEffects.On(k);
                    Lit(pill, to);
                    StudioEffects.Set(k, to, () => { if (d.Showing) d.Rebuild(); });
                };
                wrap.Children.Add(pill);
            }
            var stack = new StackPanel();
            stack.Children.Add(wrap);
            var note = Dropdown.Text("Applies the next time an app turns the camera on", 10.5, Theme.Secondary, false);
            note.TextWrapping = TextWrapping.Wrap;
            stack.Children.Add(note);
            return stack;
        }

        // ---- sliders

        static PillSlider Slider(string glyph) { return new PillSlider(glyph) { Height = 20 }; } // (thinner than the old 30)

        static FrameworkElement Display(Dropdown d)
        {
            var s = display = Slider("");
            if (brightness >= 0) s.Set(brightness / 100.0, false);
            else if (brightness == -2) s.IsEnabled = false;
            s.Changed = v => { brightness = (int)Math.Round(v * 100); Brightness.Set(brightness); };
            return Module("Display", s);
        }

        static FrameworkElement Sound(Dropdown d)
        {
            double level = Read("vol", () => Volume.Level);
            var s = soundSlider = Slider(level < 0.01 ? "" : "");
            s.Set(level, false);
            s.Changed = v => { Volume.SetSoon(v); reads["vol"] = v; s.Glyph = v < 0.01 ? "" : ""; };
            var outs = Read("outs", () => Volume.Devices(false));
            var now = outs.FirstOrDefault(o => o.Item2);
            var row = new DockPanel { Background = Brushes.Transparent, Cursor = Cursors.Hand, Margin = new Thickness(2, 7, 2, 0) };
            var chev = Dropdown.Chevron("cc:sound", open == "sound", 12);
            DockPanel.SetDock(chev, System.Windows.Controls.Dock.Right);
            row.Children.Add(chev);
            row.Children.Add(Dropdown.Text("Output: " + (now != null ? now.Item1 : "none"), 11.5, Theme.Secondary, false));
            row.MouseLeftButtonUp += (s2, e) => Unfold(d, "sound");
            var stack = new StackPanel();
            stack.Children.Add(s);
            stack.Children.Add(row);
            if (open == "sound")
            {
                var list = new StackPanel { Margin = new Thickness(-6, 4, -6, 0) };
                foreach (Tuple<string, bool, string> o in outs)
                {
                    string id = o.Item3;
                    bool phones = o.Item1.IndexOf("Headphone", StringComparison.OrdinalIgnoreCase) >= 0 || o.Item1.IndexOf("WH-", StringComparison.OrdinalIgnoreCase) >= 0;
                    list.Children.Add(Dropdown.Row(phones ? "" : "", o.Item1, o.Item2 ? "✓" : null, o.Item2, () => { Volume.SetDefault(id); reads.Remove("outs"); Change(d, null); }));
                }
                list.Children.Add(Dropdown.Link("Sound Settings…", "ms-settings:sound"));
                unfolded.Add(list);
                stack.Children.Add(list);
            }
            return Module("Sound", stack);
        }

        // A titled card around a slider (or a stack)
        static FrameworkElement Module(string title, UIElement content)
        {
            var stack = new StackPanel();
            var t = Dropdown.Text(title, 12, Theme.Primary, true);
            t.Margin = new Thickness(2, 0, 0, 6);
            stack.Children.Add(t);
            stack.Children.Add(content);
            var card = Card(stack);
            card.Padding = new Thickness(10, 8, 10, 10);
            return card;
        }

        // ---- five small round buttons; each unfolds a row of choices under them

        static readonly string[] ButtonIds = { "appearance", "keyboard", "awake", "shot", "cast" };

        static FrameworkElement Buttons(Dropdown d)
        {
            string[] glyphs = { "", "", "", "", "" }, names = { "Appearance", "Keyboard", "Keep Awake", "Screenshot", "Cast" };
            bool[] lit = { false, KeyboardLight.Level > 0, Toggles.Awake > 0, false, false };
            var row = new UniformGrid { Columns = 5 };
            for (int i = 0; i < 5; i++)
            {
                string id = "b:" + ButtonIds[i];
                var c = Circle(glyphs[i], 34, lit[i] || open == id, null);
                c.HorizontalAlignment = HorizontalAlignment.Center;
                var t = Dropdown.Text(names[i], 10, Theme.Secondary, false);
                t.HorizontalAlignment = HorizontalAlignment.Center;
                t.Margin = new Thickness(0, 3, 0, 0);
                var cell = new StackPanel { Background = Brushes.Transparent, Cursor = Cursors.Hand };
                cell.Children.Add(c);
                cell.Children.Add(t);
                cell.MouseLeftButtonUp += (s, e) => Unfold(d, id);
                row.Children.Add(cell);
            }
            var stack = new StackPanel();
            stack.Children.Add(row);
            if (open != null && open.StartsWith("b:")) { var v = View(d, open); if (v != null) { v.Margin = new Thickness(0, 8, 0, 0); unfolded.Add(v); stack.Children.Add(v); } }
            var card = Card(stack);
            card.Padding = new Thickness(6, 9, 6, 8);
            return card;
        }

        // ---- the in-place views (open = which)

        static FrameworkElement View(Dropdown d, string which)
        {
            switch (which)
            {
                case "wifi": case "bt":
                {
                    var host = new StackPanel { Margin = new Thickness(-4, 0, -4, 0) };
                    d.Into = host; // (the Wi-Fi and Bluetooth menus' own builders, drawn into this tile)
                    try { if (which == "wifi") StatusMenus.WiFi(d); else StatusMenus.Bluetooth(d); }
                    finally { d.Into = null; }
                    return host;
                }
                case "studio": return StudioPills(d);
                case "focus":
                {
                    var list = new StackPanel { Margin = new Thickness(-6, 6, -6, 0) };
                    Focus.CcRows(list, () => Change(d, null)); // (the Focus menu's own modes, colours and states: the two agree)
                    list.Children.Add(Dropdown.Row(null, "Timers and allowed apps…", "›", false, Focus.Open));
                    return list;
                }
                case "power":
                {
                    var list = new StackPanel { Margin = new Thickness(-6, 6, -6, 0) };
                    int active;
                    string exe = StatusMenus.PowerTarget(out active);
                    TrayIcon picker = StatusMenus.ModePicker(); // (only for its "More options…" menu)
                    foreach (KeyValuePair<string, int> m in StatusMenus.PowerModes())
                    {
                        int slot = m.Value;
                        list.Children.Add(Dropdown.Row(StatusMenus.ModeGlyph(m.Key), slot == 0 ? "Balanced" : m.Key, StatusMenus.ModeDetail(slot, m.Key, slot == active), slot == active,
                            exe == null || slot == active ? (Action)null : () => { StatusMenus.SetPowerMode(exe, slot); Fold(d); Recheck(d, 1500); }));
                    }
                    if (picker != null) list.Children.Add(Dropdown.Row("", "More options…", null, false, () => { Dropdown.CloseAll(); POINT p; Native.GetCursorPos(out p); TrayService.Click(picker, false, p); }));
                    return list;
                }
                case "b:appearance":
                {
                    string[] modes = { "dark", "light", "auto" };
                    return Chips(new[] { "Dark", "Light", "Auto" }, Array.IndexOf(modes, Appearance.Mode), i => { Appearance.Set(modes[i]); Change(d, null); });
                }
                case "b:keyboard": return Chips(new[] { "Off", "Low", "Med", "High" }, KeyboardLight.Level, i => { KeyboardLight.Set(i); Change(d, null); });
                case "b:awake": return Chips(new[] { "Off", "1 hour", "Plugged", "Always" }, Toggles.Awake, i => { Toggles.SetAwake(i); Change(d, null); });
                case "b:shot": return Chips(new[] { "Area", "Screen", "Record" }, -1, i => { Dropdown.CloseAll(); if (i == 0) MenuBar.Keys(0x5B, 0x10, 0x53); else if (i == 1) MenuBar.Keys(0x5B, 0x2C); else MenuBar.Keys(0x5B, 0x10, 0x52); }); // Win+Shift+S, Win+PrtScn, Win+Shift+R
                case "b:cast": return Chips(new[] { "Cast", "Project" }, -1, i => { Dropdown.CloseAll(); if (i == 0) MenuBar.Keys(0x5B, 0x4B); else MenuBar.Keys(0x5B, 0x50); }); // Win+K, Win+P
            }
            return null;
        }

        static FrameworkElement Chips(string[] names, int on, Action<int> pick)
        {
            var row = new UniformGrid { Columns = names.Length };
            for (int i = 0; i < names.Length; i++)
            {
                int k = i;
                var chip = Pill(names[i], i == on, () => pick(k));
                chip.Margin = new Thickness(2, 0, 2, 0);
                chip.Padding = new Thickness(4, 0, 4, 0); // (4 columns in a tile: 12 px a side left "Plugged" no room)
                ((FrameworkElement)chip.Child).HorizontalAlignment = HorizontalAlignment.Center;
                row.Children.Add(chip);
            }
            return row;
        }

        // ---- Now Playing: cover, title, artist, a progress line (a scale: no layout), previous / play-pause / next

        static Action mediaHook;
        static ScaleTransform progress;

        static void Unhook(object s, EventArgs e)
        {
            if (s != null && shownIn != null && s != shownIn) return; // (an older panel finishing its close: the statics are a newer one's)
            if (s != null) { shownIn = null; display = glassSlider = null; placed.Clear(); unfolded.Clear(); extras.Clear(); } // (closed: let the window go)
            if (mediaHook != null) Media.Changed -= mediaHook;
            mediaHook = null;
            if (progress != null) progress.BeginAnimation(ScaleTransform.ScaleXProperty, null); // (a song-long clock would keep WPF drawing after the panel closed)
            progress = null;
        }

        static FrameworkElement NowPlaying(Dropdown d)
        {
            var art = new Border { Width = 46, Height = 46, CornerRadius = new CornerRadius(9), Background = Theme.FillHover, Margin = new Thickness(0, 0, 10, 0) };
            var title = Dropdown.Text("", 12.5, Theme.Primary, true);
            var artist = Dropdown.Text("", 11.5, Theme.Secondary, false);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            buttons.Children.Add(MediaButton("", Media.Previous));
            var play = MediaButton("", Media.Toggle);
            buttons.Children.Add(play);
            buttons.Children.Add(MediaButton("", Media.Next));
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(title);
            text.Children.Add(artist);
            var dp = new DockPanel();
            DockPanel.SetDock(art, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(buttons, System.Windows.Controls.Dock.Right);
            dp.Children.Add(art);
            dp.Children.Add(buttons);
            dp.Children.Add(text);
            var fill = new Border { Height = 3, CornerRadius = new CornerRadius(1.5), Background = Theme.Primary, RenderTransformOrigin = new Point(0, 0.5) };
            var scale = new ScaleTransform(0, 1);
            fill.RenderTransform = scale;
            var line = new Grid { Margin = new Thickness(2, 9, 2, 0), ClipToBounds = true };
            line.Children.Add(new Border { Height = 3, CornerRadius = new CornerRadius(1.5), Background = Theme.FillHover });
            line.Children.Add(fill);
            var stack = new StackPanel();
            stack.Children.Add(dp);
            stack.Children.Add(line);
            bool live = false; // (set after the first show: a rebuild from inside the build looped forever in Edit Controls with nothing playing)
            Action show = () =>
            {
                if (!Media.Has)
                {
                    if (live && !editing && d.Showing) { d.Rebuild(); return; } // (the song ended: the card leaves)
                    title.Text = "Not playing"; artist.Text = ""; art.Background = Theme.FillHover;
                    scale.BeginAnimation(ScaleTransform.ScaleXProperty, null); scale.ScaleX = 0;
                    return;
                }
                title.Text = Media.Title ?? "";
                artist.Text = Media.Artist ?? "";
                art.Background = Media.Art != null ? new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill } : (Brush)Theme.FillHover;
                ((TextBlock)play.Child).Text = Media.Playing ? "" : "";
                double len = Media.Duration.TotalSeconds, at = len > 0 ? Math.Min(1, Media.Position.TotalSeconds / len) : 0;
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                scale.ScaleX = at;
                if (Media.Playing && len > 0 && at < 1)
                {
                    var a = new DoubleAnimation(at, 1, TimeSpan.FromSeconds(len * (1 - at)));
                    Timeline.SetDesiredFrameRate(a, 8); // (a 3 px line: 8 steps a second look continuous and cost next to nothing)
                    scale.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                }
            };
            show();
            live = true;
            progress = scale;
            mediaHook = show;
            Media.Changed += mediaHook;
            var card = Card(stack);
            card.Padding = new Thickness(9, 9, 9, 9);
            art.Cursor = Cursors.Hand;
            art.MouseLeftButtonUp += (s, e) => { Dropdown.CloseAll(); Media.OpenApp(); };
            return card;
        }

        static Border MediaButton(string glyph, Action run)
        {
            var b = Theme.Hover(new Border { Width = 32, Height = 30, CornerRadius = new CornerRadius(8), Child = Dropdown.Glyph(glyph, 14, Theme.Primary), Cursor = Cursors.Hand }, Brushes.Transparent);
            b.MouseLeftButtonUp += (s, e) =>
            {
                e.Handled = true;
                if (glyph == "") { var t = (TextBlock)b.Child; t.Text = t.Text == "" ? "" : ""; } // (shows the new state at once; Windows confirms a moment later)
                Run(run);
            };
            return b;
        }

        // ---------------------------------------------------------- Edit Controls

        static Point dragFrom;
        static bool dragging;

        static void Editable(Dropdown d, Border wrap, string id, bool wide)
        {
            ((UIElement)wrap.Child).IsHitTestVisible = false; // (the tile itself doesn't switch while you arrange)
            wrap.Cursor = Cursors.SizeAll;
            var badges = new Grid { Margin = new Thickness(-6, -6, -6, 0), VerticalAlignment = VerticalAlignment.Top };
            var remove = Badge("", "Remove");
            remove.HorizontalAlignment = HorizontalAlignment.Left;
            Action removeTile = () => Edit(d, l => l.RemoveAll(p => p.Key == id));
            remove.MouseLeftButtonUp += (s, e) => { e.Handled = true; removeTile(); };
            Dropdown.KeyboardAction(remove, "Remove " + Name(id), removeTile);
            badges.Children.Add(remove);
            if (CcLayout.Sizable(id))
            {
                var size = Badge(wide ? "" : "", wide ? "Make small" : "Make wide"); // (back-to-window / full-screen arrows)
                size.HorizontalAlignment = HorizontalAlignment.Right;
                Action resize = () => Edit(d, l => { int i = l.FindIndex(p => p.Key == id); if (i >= 0) l[i] = new KeyValuePair<string, bool>(id, !wide); });
                size.MouseLeftButtonUp += (s, e) => { e.Handled = true; resize(); };
                Dropdown.KeyboardAction(size, (wide ? "Make small: " : "Make wide: ") + Name(id), resize);
                badges.Children.Add(size);
            }
            var g = new Grid();
            var tile = wrap.Child;
            wrap.Child = null;
            g.Children.Add(tile);
            g.Children.Add(badges);
            wrap.Child = g;
            wrap.Focusable = true;
            System.Windows.Automation.AutomationProperties.SetName(wrap, Name(id) + ", use Control and an arrow to reorder");
            wrap.GotKeyboardFocus += (s, e) => { if (e.NewFocus == wrap) wrap.Opacity = 0.8; };
            wrap.LostKeyboardFocus += (s, e) => { if (e.OldFocus == wrap) wrap.Opacity = 1; };
            wrap.KeyDown += (s, e) =>
            {
                if (e.OriginalSource != wrap || Keyboard.Modifiers != ModifierKeys.Control) return;
                int delta = e.Key == Key.Left || e.Key == Key.Up ? -1 : e.Key == Key.Right || e.Key == Key.Down ? 1 : 0;
                if (delta == 0) return;
                e.Handled = true;
                Edit(d, items =>
                {
                    int i = items.FindIndex(p => p.Key == id);
                    int to = i + delta;
                    if (i < 0 || to < 0 || to >= items.Count) return;
                    var tileItem = items[i];
                    items.RemoveAt(i);
                    items.Insert(to, tileItem);
                });
                d.Dispatcher.BeginInvoke(new Action(() => { var next = placed.FirstOrDefault(p => Equals(p.Tag, id)); if (next != null) next.Focus(); }));
            };
            // drag to reorder: the tile follows the pointer (a translate), lands where you let go
            var tt = (TranslateTransform)wrap.RenderTransform;
            wrap.MouseLeftButtonDown += (s, e) => { if (badges.IsMouseOver) return; dragFrom = e.GetPosition(d.Body); dragging = false; wrap.CaptureMouse(); e.Handled = true; };
            wrap.MouseMove += (s, e) =>
            {
                if (!wrap.IsMouseCaptured) return;
                Vector v = e.GetPosition(d.Body) - dragFrom;
                if (!dragging && v.Length < 4) return;
                if (!dragging) { dragging = true; wrap.Opacity = 0.85; Panel.SetZIndex(wrap, 9); }
                tt.X = v.X; tt.Y = v.Y;
            };
            wrap.MouseLeftButtonUp += (s, e) =>
            {
                if (!wrap.IsMouseCaptured) return;
                wrap.ReleaseMouseCapture();
                if (!dragging) return;
                dragging = false;
                Point at = e.GetPosition(d.Body);
                FrameworkElement over = placed.FirstOrDefault(p => p != wrap && new Rect(p.TranslatePoint(new Point(0, 0), d.Body), p.RenderSize).Contains(at));
                if (over == null) { Change(d, null); return; } // (glides back)
                string to = (string)over.Tag;
                Point mid = over.TranslatePoint(new Point(over.RenderSize.Width / 2, over.RenderSize.Height / 2), d.Body);
                bool after = over.RenderSize.Width < d.Body.ActualWidth * 0.7 ? at.X > mid.X : at.Y > mid.Y; // (a small tile: its right half = after it)
                Edit(d, l =>
                {
                    int i = l.FindIndex(p => p.Key == id);
                    if (i < 0) return;
                    var me = l[i];
                    l.RemoveAt(i);
                    int j = l.FindIndex(p => p.Key == to);
                    l.Insert(j < 0 ? l.Count : after ? j + 1 : j, me);
                });
            };
        }

        static void Edit(Dropdown d, Action<List<KeyValuePair<string, bool>>> change)
        {
            var l = CcLayout.Load();
            change(l);
            CcLayout.Save(l);
            Change(d, null);
        }

        static Border Badge(string glyph, string tip)
        {
            var b = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = Theme.FillHover2, Child = Dropdown.Glyph(glyph, 9, Theme.Primary), Cursor = Cursors.Hand, ToolTip = tip };
            return b;
        }

        // The shelf: tiles not in Control Center, + to add; Done ends editing
        static void Shelf(Dropdown d, List<KeyValuePair<string, bool>> items)
        {
            var missing = CcLayout.All.Where(id => !items.Any(p => p.Key == id)).ToList();
            var stack = new StackPanel();
            stack.Children.Add(Dropdown.Section(missing.Count > 0 ? "Add Controls" : "Every control is in Control Center"));
            foreach (string id in missing)
            {
                string k = id;
                Action add = () => Edit(d, l => l.Add(new KeyValuePair<string, bool>(k, false)));
                var row = Dropdown.Row(Glyph(id), Name(id), "+", false, add);
                Dropdown.KeyboardAction(row, "Add " + Name(id), add);
                stack.Children.Add(row);
            }
            var card = Mover(Card(stack), "~shelf");
            d.Add(card);
            var bottom = Mover(new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, Gap, 0, 2) }, "~bottom");
            var reset = Pill("Reset", false, () => { Settings.Set("cc_layout", CcLayout.Default); Change(d, null); });
            reset.Margin = new Thickness(0, 0, 8, 0);
            bottom.Children.Add(reset);
            bottom.Children.Add(Pill("Done", true, () => Change(d, () => editing = false)));
            d.Add(bottom);
        }

        // ---------------------------------------------------------- the motion

        static int changes;

        // What the Studio tile shows: no camera, and each effect on or off
        static string StudioSnap() { return StudioEffects.Missing + ":" + StudioEffects.On(0) + StudioEffects.On(1) + StudioEffects.On(2) + StudioEffects.On(3); }

        // The slow system reads (network name, airplane, hotspot, Live Captions, outputs: ~45 ms a build) once per state, not per rebuild
        static readonly Dictionary<string, object> reads = new Dictionary<string, object>();
        static bool keepReads;
        // A system value the panel shows: the last one read (read here only the first time; Fresh reads them all again off the UI thread)
        static T Read<T>(string key, Func<T> read)
        {
            readers[key] = () => read();
            object v;
            if (!reads.TryGetValue(key, out v))
            {
                var snapshot = initialReads;
                if (snapshot == null || !snapshot.TryGetValue(key, out v)) v = read();
                reads[key] = v;
            }
            return (T)v;
        }
        static readonly Dictionary<string, Func<object>> readers = new Dictionary<string, Func<object>>();
        static int checks; static Stopwatch openedAt = new Stopwatch();
        internal static void StartOpening() { openedAt.Restart(); }

        // Publish once without waiting for the dispatcher. It may still be constructing the first window.
        // Only missing values use the snapshot. Fresh owns all subsequent updates.
        static volatile Dictionary<string, object> initialReads;
        static bool startedReads;
        internal static void Prefetch()
        {
            if (checks != 0 || startedReads) return;
            startedReads = true;
            var layout = CcLayout.Load();
            bool connection = layout.Any(p => p.Key == "conn"), sound = layout.Any(p => p.Key == "sound"), captions = layout.Any(p => p.Key == "captions");
            if (!connection && !sound && !captions) return;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var initial = new Dictionary<string, object>();
                try
                {
                    if (connection) { initial["net"] = Network(); initial["spot"] = Toggles.HotspotOn; }
                    if (sound) { initial["vol"] = Volume.Level; initial["outs"] = Volume.Devices(false); }
                    if (captions) initial["captions"] = Toggles.Captions;
                }
                catch (Exception e) { Log.Write(e); }
                initialReads = initial;
            });
        }

        // After a switch: the system is read again in ms (off the UI thread); a change redraws the panel. Unchanged, it looks once
        // more 1.8 s later and then redraws anyway, so a switch that didn't take shows its real state. Replaces a full rebuild that
        // read everything on the UI thread (~160 ms) and could flip a just-pressed icon back while the system caught up
        static void Recheck(Dropdown d, int ms) { int run = ++checks; Delay(ms, () => Fresh(d, run, 2)); }
        static void Delay(int ms, Action a) { var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(Math.Max(1, ms)) }; t.Tick += (s, e) => { t.Stop(); a(); }; t.Start(); }
        static void Fresh(Dropdown d, int run, int passes)
        {
            initialReads = null;
            if (run != checks || shownIn != d || !d.Still(d.Opening)) return; // (Still, not Showing: a warm panel is still parked while its glass is read, and its values were left stale)
            var jobs = readers.ToList();
            ThreadPool.QueueUserWorkItem(_ =>
            {
                var got = new Dictionary<string, object>();
                foreach (var j in jobs) { try { got[j.Key] = j.Value(); } catch (Exception e) { Log.Write(e); } }
                d.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (run != checks || shownIn != d || !d.Still(d.Opening)) return; // (Still, not Showing: a warm panel is still parked while its glass is read, and its values were left stale)
                    bool changed = got.Any(g => { object was; return !reads.TryGetValue(g.Key, out was) || !Same(was, g.Value); });
                    foreach (var g in got) reads[g.Key] = g.Value;
                    if (changed || passes == 1) Redraw(d, run);
                    else if (passes > 1) Delay(1800, () => Fresh(d, run, passes - 1));
                }));
            });
        }
        static bool Same(object a, object b)
        {
            var x = a as System.Collections.IEnumerable; var y = b as System.Collections.IEnumerable;
            if (x != null && y != null && !(a is string)) return x.Cast<object>().SequenceEqual(y.Cast<object>());
            return Equals(a, b);
        }
        // Not over a running animation or a drag: after the opening's spring (420 ms), and once no slider holds the mouse
        static int pendingRedraw = -1;
        static void Redraw(Dropdown d, int run)
        {
            if (pendingRedraw == run) return;
            if (run != checks || shownIn != d || !d.Still(d.Opening)) return; // (Still, not Showing: a warm panel is still parked while its glass is read, and its values were left stale)
            double wait = openedAt.IsRunning ? 450 - openedAt.Elapsed.TotalMilliseconds : 0;
            var held = Mouse.Captured as DependencyObject;
            if (wait > 0 || (held != null && d.IsAncestorOf(held)))
            {
                pendingRedraw = run;
                Delay(wait > 0 ? (int)wait + 1 : 250, () => { if (pendingRedraw == run) { pendingRedraw = -1; Redraw(d, run); } });
                return;
            }
            Change(d, null);
        }

        // Unfold one view, or fold it away again
        static void Unfold(Dropdown d, string id) { if (open == id) Fold(d); else Change(d, () => open = id); }

        // Everything that moves as a block: the tiles, then the rows that aren't tiles (Edit Controls, the shelf, Done)
        static IEnumerable<FrameworkElement> Movers() { return placed.Concat(extras); }
        static readonly List<FrameworkElement> extras = new List<FrameworkElement>();
        static T Mover<T>(T e, string tag) where T : FrameworkElement { e.Tag = tag; e.RenderTransform = new TranslateTransform(); extras.Add(e); return e; }

        // One spring for a change: step(p = spring progress, t = time 0..1), from the first frame drawn (the rebuild's frame doesn't
        // eat the start) to the end, then done; the per-frame hook goes away with it. Same length and curve as Dropdown.ShapeTo.
        static void Frames(Dropdown d, Action<double, double> step, Action done)
        {
            int ms = Motion.Ms("menus", 420), run = ++changes;
            var ease = Motion.Smooth(ms);
            step(0, 0);
            Stopwatch clock = null; int ticks = 0;
            EventHandler tick = null;
            tick = (s, e) =>
            {
                if (run != changes || !d.Showing) { CompositionTarget.Rendering -= tick; return; }
                if (clock == null) { if (++ticks < 2) return; clock = Stopwatch.StartNew(); } // (from the 2nd frame: the 1st draws the new panel, 25-45 ms, and ate the start)
                double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms);
                step(ease.Progress(t), t);
                if (t < 1) return;
                CompositionTarget.Rendering -= tick;
                if (done != null) done();
            };
            CompositionTarget.Rendering += tick;
        }

        static double Fade(double t) { return Motion.Standard.Progress(Math.Min(1, t * 420 / 180)); } // (views fade in the first 180 ms of the spring)

        // A clip that shows w x h of a tile from its corner (rounded like the card; 4 px spare round it for the Studio glow)
        static void ClipTo(FrameworkElement e, double w, double h)
        {
            var g = e.Clip as RectangleGeometry;
            if (g == null) e.Clip = g = new RectangleGeometry { RadiusX = 21, RadiusY = 21 };
            g.Rect = new Rect(-4, -4, Math.Max(0, w) + 8, Math.Max(0, h) + 8);
        }

        // FLIP: note where every tile is and how big, change, rebuild once and lay out once, then each tile glides from its old
        // place to its new one, a tile that grew is revealed by its clip growing from its old size (it looks like it resizes;
        // its text is never stretched), and new views fade and scale in ("menus" look); the glass springs with them (Fit)
        static void Change(Dropdown d, Action mutate)
        {
            var before = new Dictionary<string, Rect>();
            foreach (FrameworkElement t in Movers()) if (t.IsLoaded) before[(string)t.Tag] = new Rect(t.TranslatePoint(new Point(0, 0), d.Body), t.RenderSize);
            string wasOpen = open; bool wasEditing = editing;
            if (mutate != null) mutate();
            keepReads = true;
            d.Rebuild();
            if (!Motion.On("menus") || !d.Showing) return;
            d.UpdateLayout(); // (the one layout; every frame after it only moves things)
            var moves = new List<Tuple<TranslateTransform, Vector>>();
            var grows = new List<Tuple<FrameworkElement, Size, Size>>();
            var fresh = new List<UIElement>();
            foreach (FrameworkElement t in Movers())
            {
                Rect was;
                if (!before.TryGetValue((string)t.Tag, out was)) { fresh.Add(t); continue; }
                Vector v = was.TopLeft - t.TranslatePoint(new Point(0, 0), d.Body);
                if (v.Length >= 0.5) moves.Add(Tuple.Create((TranslateTransform)t.RenderTransform, v));
                if (placed.Contains(t) && (t.ActualHeight > was.Height + 0.5 || t.ActualWidth > was.Width + 0.5)) grows.Add(Tuple.Create(t, was.Size, t.RenderSize));
            }
            if (open != wasOpen || editing != wasEditing) fresh.AddRange(unfolded);
            foreach (UIElement f in fresh) { f.RenderTransformOrigin = new Point(0.5, 0); if (!(f.RenderTransform is TranslateTransform)) f.RenderTransform = new ScaleTransform(); }
            Frames(d, (p, t) =>
            {
                foreach (var m in moves) { m.Item1.X = m.Item2.X * (1 - p); m.Item1.Y = m.Item2.Y * (1 - p); }
                double q = Math.Min(1, p);
                foreach (var g in grows) ClipTo(g.Item1, g.Item2.Width + (g.Item3.Width - g.Item2.Width) * q, g.Item2.Height + (g.Item3.Height - g.Item2.Height) * q);
                double o = Fade(t);
                foreach (UIElement f in fresh)
                {
                    f.Opacity = o;
                    var s = f.RenderTransform as ScaleTransform;
                    if (s != null) s.ScaleX = s.ScaleY = 0.96 + 0.04 * o;
                }
            }, () => { foreach (var g in grows) g.Item1.Clip = null; });
        }

        // Folding: played on the panel as it is (the view fades and shrinks away, its tile's clip closes over it, everything under
        // it slides up, the glass follows), and only then rebuilt once, already in its end state: so folding is a real shrink,
        // not a snap followed by a slide
        static void Fold(Dropdown d)
        {
            if (!Motion.On("menus") || !d.Showing || unfolded.Count == 0) { Change(d, () => open = null); return; }
            d.UpdateLayout();
            var views = unfolded.Select(v => new { V = v, Top = v.TranslatePoint(new Point(0, -v.Margin.Top), d.Body).Y, H = v.ActualHeight + v.Margin.Top + v.Margin.Bottom }).ToList();
            double total = views.Sum(v => v.H);
            var moves = new List<Tuple<TranslateTransform, double>>();
            var shrinks = new List<Tuple<FrameworkElement, Size, double>>();
            foreach (FrameworkElement m in Movers())
            {
                double top = m.TranslatePoint(new Point(0, 0), d.Body).Y;
                double up = views.Where(v => v.Top + v.H <= top + 0.5).Sum(v => v.H);
                if (up > 0) moves.Add(Tuple.Create((TranslateTransform)m.RenderTransform, up));
                double inside = views.Where(v => m.IsAncestorOf(v.V)).Sum(v => v.H);
                if (inside > 0) shrinks.Add(Tuple.Create(m, m.RenderSize, inside));
            }
            foreach (var v in views) { v.V.RenderTransformOrigin = new Point(0.5, 0); v.V.RenderTransform = new ScaleTransform(); }
            d.ShapeTo(d.Shown - total);
            Frames(d, (p, t) =>
            {
                foreach (var m in moves) m.Item1.Y = -m.Item2 * p;
                foreach (var s in shrinks) ClipTo(s.Item1, s.Item2.Width, s.Item2.Height - s.Item3 * p);
                double o = 1 - Fade(t);
                foreach (var v in views) { v.V.Opacity = o; var sc = (ScaleTransform)v.V.RenderTransform; sc.ScaleX = sc.ScaleY = 0.96 + 0.04 * o; }
            }, () => { open = null; keepReads = true; d.Rebuild(); }); // (the new layout is where the spring ended: nothing jumps)
        }

        // ---------------------------------------------------------- test hooks (CcPerf)

        static Dropdown shownIn;
        static PillSlider glassSlider;
        internal static void PerfUnfold(string id) { if (shownIn != null) Unfold(shownIn, id); }
        internal static void PerfEdit(bool on) { if (shownIn != null) Change(shownIn, () => { editing = on; open = null; }); }
        internal static readonly Dictionary<string, double> MakeMs = new Dictionary<string, double>();
        internal static System.Windows.Window PerfWindow() { return shownIn; }
        // Plays a round button's flip look only (no switch is changed): the first circle in the panel
        internal static void PerfFlip(bool on, string fx)
        {
            Func<DependencyObject, Grid> find = null;
            find = o => { var g = o as Grid; if (g != null && g.Tag is bool) return g; for (int i = 0; i < VisualTreeHelper.GetChildrenCount(o); i++) { var r = find(VisualTreeHelper.GetChild(o, i)); if (r != null) return r; } return null; };
            Grid c = shownIn == null ? null : find(shownIn);
            if (c != null) Flip(c, on, IconColors.Blue, fx);
        }
        internal static void PerfGlass(double v) { if (glassSlider != null) glassSlider.Set(v, true); }
        static PillSlider soundSlider;
        // The volume slider's drag as the owner does it, but its level written back unchanged (no system change): the slider's
        // own frame plus the audio call each step costs
        internal static void PerfVolume(double v, double keep) { if (soundSlider == null) return; soundSlider.Set(v, false); Volume.SetSoon(keep); }
        // A refresh like the one 1.2 s after a switch is pressed (StatusMenus.Later): a full rebuild that reads again
        internal static void PerfRefresh() { if (shownIn != null) shownIn.Rebuild(); }
        // The panel as drawn now, to a PNG (its own visuals, not a screen capture)
        internal static void PerfPicture(string file, Dropdown d = null)
        {
            if ((d ?? shownIn) == null) return;
            var root = (d ?? shownIn).Body;
            var r = new RenderTargetBitmap((int)Math.Ceiling(root.ActualWidth * 2), (int)Math.Ceiling(root.ActualHeight * 2), 192, 192, PixelFormats.Pbgra32);
            var v = new DrawingVisual();
            using (var c = v.RenderOpen()) { c.DrawRectangle(new SolidColorBrush(Color.FromRgb(40, 40, 46)), null, new Rect(0, 0, root.ActualWidth, root.ActualHeight)); c.DrawRectangle(new VisualBrush(root), null, new Rect(0, 0, root.ActualWidth, root.ActualHeight)); }
            r.Render(v);
            var e = new PngBitmapEncoder(); e.Frames.Add(BitmapFrame.Create(r));
            using (var f = System.IO.File.Create(file)) e.Save(f);
        }

        // ---------------------------------------------------------- pieces

        static Border Card(UIElement child)
        {
            return new Border { CornerRadius = new CornerRadius(18), Background = Theme.Fill, Padding = new Thickness(10), Child = child };
        }

        static void Hoverable(Border b)
        {
            b.Cursor = Cursors.Hand;
            b.MouseEnter += (s, e) => b.Background = Theme.FillHover;
            b.MouseLeave += (s, e) => b.Background = Theme.Fill;
        }

        // A round button: lit in its own colour (Settings > Icon Colours > Control Center) or the "on" white
        static Grid Circle(string glyph, double size, bool on, Color? tint)
        {
            var c = new Grid { Width = size, Height = size, Cursor = Cursors.Hand };
            c.Children.Add(new Ellipse());
            c.Children.Add(Dropdown.Glyph(glyph, Math.Round(size * 0.36), Theme.Primary));
            Paint(c, on, tint);
            Motion.SpringPress(c);
            c.MouseEnter += (s, e) => { if (!(bool)c.Tag) Fill(c).Fill = Theme.FillHover2; }; // (an off circle lights a little under the pointer)
            c.MouseLeave += (s, e) => { if (!(bool)c.Tag) Fill(c).Fill = Theme.FillHover; };
            return c;
        }

        // (found by type: a ripple ring goes in at index 0 while it plays)
        static Ellipse Fill(Grid c) { return c.Children.OfType<Ellipse>().Last(); }
        static TextBlock Icon(Grid c) { return c.Children.OfType<TextBlock>().First(); }

        static void Paint(Grid c, bool on, Color? tint)
        {
            bool own = tint.HasValue && IconColors.On("control_center");
            c.Tag = on;
            Fill(c).Fill = !on ? Theme.FillHover : own ? IconColors.Brush(tint.Value) : Theme.OnFill;
            Icon(c).Foreground = !on ? Theme.Primary : own ? (tint.Value == IconColors.Yellow ? Brushes.Black : Brushes.White) : Theme.OnInk;
        }

        // A switch flipped by a click: the colour crossfades to the new state and the icon moves (on: it swells, or Airplane
        // takes off, or a connection sends out one ring; off: it dips). Settings > Animations "Control Center toggles"
        static void Flip(Grid c, bool on, Color? tint, string fx = null)
        {
            var was = Fill(c).Fill as SolidColorBrush;
            var wasInk = Icon(c).Foreground as SolidColorBrush;
            Paint(c, on, tint);
            if (!Motion.Rich("cc_toggles")) return;
            var dur = TimeSpan.FromMilliseconds(Motion.Ms("cc_toggles", 220));
            Glide(Fill(c), Shape.FillProperty, was, dur);
            Glide(Icon(c), TextBlock.ForegroundProperty, wasInk, dur);
            TextBlock icon = Icon(c);
            if (!on) { Motion.Swell(icon, "cc_toggles", 300, 1, 0.8, 1); return; }
            if (fx == "turn") Motion.Turn(icon, "cc_toggles", -45, 480, 0.7);
            else Motion.Swell(icon, "cc_toggles", 380, 1, 1.25, 1);
            if (fx == "ring") Motion.RingOnce(c, Fill(c).Fill, "cc_toggles", c.Width, 1, 1.45, 520);
        }

        // From the old colour to the one just set, then the set (theme) brush itself again
        static void Glide(DependencyObject e, DependencyProperty dp, SolidColorBrush from, TimeSpan dur)
        {
            var to = e.GetValue(dp) as SolidColorBrush;
            if (from == null || to == null || from.Color == to.Color) return;
            var b = new SolidColorBrush(from.Color);
            var a = new ColorAnimation(to.Color, dur) { EasingFunction = Motion.Standard };
            a.Completed += (s, x) => { if (e.GetValue(dp) == b) e.SetValue(dp, to); };
            e.SetValue(dp, b);
            b.BeginAnimation(SolidColorBrush.ColorProperty, a);
        }

        static Border Pill(string text, bool on, Action click)
        {
            var label = Dropdown.Text(text, 12, Theme.Primary, on);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            label.VerticalAlignment = VerticalAlignment.Center;
            var b = new Border { Height = 28, CornerRadius = new CornerRadius(14), Padding = new Thickness(12, 0, 12, 0), Cursor = Cursors.Hand, Child = label };
            Lit(b, on);
            b.MouseEnter += (s, e) => { if (b.Tag == null) b.Background = Theme.FillHover2; };
            b.MouseLeave += (s, e) => { if (b.Tag == null) b.Background = Theme.FillHover; };
            Motion.SpringPress(b);
            if (click != null)
            {
                b.MouseLeftButtonUp += (s, e) => { e.Handled = true; Run(click); };
                Dropdown.KeyboardAction(b, text, () => Run(click));
            }
            return b;
        }

        static void Lit(Border b, bool on)
        {
            b.Tag = on ? "on" : null;
            b.Background = on ? Theme.OnFill : Theme.FillHover;
            ((TextBlock)b.Child).Foreground = on ? Theme.OnInk : Theme.Primary;
        }

        static void Run(Action a) { if (a == null) return; try { a(); } catch (Exception e) { Log.Write(e); } }
    }
}
