// Glass dock: a floating glass pill at the bottom centre with pinned apps, open apps (dot underneath),
// the Apps grid, Control Center and Trash. Icons magnify under the mouse and bounce while an app opens, like macOS.
// Doesn't reserve screen space: it slides away while a window covers its spot (a maximized one, say) and
// slides back up when the mouse touches the bottom edge.
// Settings dock_size (icon size, 36-72) and dock_position (bottom | left | right) are read when it starts or Reloads.
// Layout works in "along" (the dock's length: every x in Dock) and "inward" (away from its screen edge, every lift)
// coordinates; IconLayer.Box maps them onto the window.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace Glass
{
    public enum DockKind { App, Apps, Control, Trash, Separator, Divider, Downloads, Mission, Games } // Divider: the second line (before Control Center and Trash)

    public class DockItem
    {
        public DockKind Kind;
        public AppEntry App;
        public bool Pinned;
        public List<AppWindow> Wins = new List<AppWindow>(); // its open windows (the dot, previews, the count, Hide/Quit)
        // windows hidden to the tray (Discord, Slack, Spotify on X): closed, as on the taskbar (no dot, no preview), but a click
        // on the icon shows the app the tray's way (Core.cs Windows.Activate)
        public List<AppWindow> Tucked = new List<AppWindow>();
        public Grid Visual;
        public Image Icon;
        public Ellipse Dot;
        public Border Badge; // red pill with how many notifications the app has waiting
        public TextBlock BadgeCount;
        // The hover bubble: the name and, while open, how many windows ("Claude · 2 windows"); Previews can show it too
        public string Bubble { get { return Kind == DockKind.App && Wins.Count > 0 ? Label + " · " + Wins.Count + (Wins.Count == 1 ? " window" : " windows") : Label; } }
        public double Scale = 1, X, Lift, Shift; // Shift: how far it still has to glide to its place
        public DateTime BounceUntil, BounceFrom;
        public bool Launch; // a launch bounce (the picked look: decaying hops); false = an attention bounce (Classic)
        public bool Attention; // the app flashed (wants you): it bounces until you switch to it
        public string Key { get { return Kind == DockKind.App ? App.Id : Kind.ToString(); } }
        public string Label
        {
            get
            {
                switch (Kind)
                {
                    case DockKind.Apps: return "Apps";
                    case DockKind.Control: return "Control Center";
                    case DockKind.Trash: return "Trash";
                    case DockKind.Downloads: return "Downloads";
                    case DockKind.Mission: return "Mission Control";
                    case DockKind.Games: return "Games";
                    default: return App.Name;
                }
            }
        }
        public bool IsLine { get { return Kind == DockKind.Separator || Kind == DockKind.Divider; } }
        public bool Movable { get { return Kind == DockKind.App || Kind == DockKind.Apps; } }
    }

    public class Dock
    {
        // Sizes for 48 DIP icons times Unit (dock_size / 48). PillHeight is the pill's thickness on a side dock too.
        public static double IconSize = 48, Slot = 58, Pad = 9, PillHeight = 66, SepWidth = 15, Unit = 1, Foot = 10, Headroom = 78;
        public const double Gap = 8;
        public static int Side; // the screen edge it sits on: 0 bottom, -1 left, 1 right
        const double MaxScale = 1.55;
        static double Radius = 120;
        IconLayer layer;
        readonly List<DockItem> items = new List<DockItem>();
        DispatcherTimer refreshDebounce;
        bool hovering, animating, hidden, covered;
        double mouseX;
        DateTime coverChecked, keepUntil;
        TimeSpan lastRender;
        bool relayout; // the icons' order or count changed: the next frame starts their glide to the new places
        DispatcherTimer watch;
        long trashCount = -1;

        public static bool Magnify = true;
        public bool Off { get; private set; } // switched off in Glass's settings: hidden, no longer watching

        public void SetOn(bool on)
        {
            Off = !on;
            Previews.CloseAll();
            if (on) { hidden = true; coverChecked = DateTime.MinValue; Watch(); } // slides in unless something covers its spot
            else { hidden = true; layer.Visibility = Visibility.Hidden; }
        }

        public static void ReadSettings()
        {
            string pos = Settings.Get("dock_position", "bottom");
            Use(SetSize(), pos == "left" ? -1 : pos == "right" ? 1 : 0);
        }

        static double SetSize() { return Math.Max(36, Math.Min(72, Settings.Num("dock_size", 48))); }

        // Many apps open: the icon size that still fits the screen (as on a Mac the dock shrinks, and grows back to the
        // set size as they close). The length scales with the size, apart from 40 at the ends.
        public static double FitSize(int icons, int lines, double room, bool magnify)
        {
            double set = SetSize(), k = set / 48;
            double need = (icons * 58 + lines * 15 + 2 * 9 + (magnify ? (MaxScale - 1) * 120 : 0)) * k + 40;
            // (in steps of 4: every app opened or closed would otherwise build a new dock window)
            return need <= room ? set : Math.Max(24, Math.Floor(set * (room - 40) / (need - 40) / 4) * 4);
        }

        // Self-check (--shot and the build checks): few icons keep the set size; many shrink in steps and still fit
        public static string FitCheck()
        {
            double set = SetSize(), few = FitSize(10, 3, 1700, true), many = FitSize(40, 3, 1700, true), lots = FitSize(400, 3, 1700, true);
            double k = many / 48, length = (40 * 58 + 3 * 15 + 18 + (MaxScale - 1) * 120) * k + 40;
            bool ok = few == set && many < set && many % 4 == 0 && length <= 1700 && lots == 24;
            return (ok ? "PASS" : "FAIL") + " dock fits many apps (" + set + " -> " + many + " for 40 icons, " + lots + " at most)";
        }

        static void Use(double icon, int side)
        {
            double k = icon / 48;
            IconSize = icon; Unit = k; Slot = 58 * k; Pad = 9 * k; PillHeight = 66 * k; SepWidth = 15 * k; Foot = 10 * k; Headroom = 78 * k; Radius = 120 * k;
            Side = side;
        }

        // dock_size or dock_position changed: a new window at the new size and edge, the icons rebuilt in it
        public void Reload()
        {
            ReadSettings();
            Rebuild();
        }

        void Rebuild()
        {
            Previews.CloseAll();
            hoverTimer.Stop();
            pressed = hoverItem = springItem = held = null;
            dragging = dragHover = false;
            IconLayer old = layer;
            bool wasHidden = hidden;
            layer = new IconLayer(this);
            // Hidden (a fullscreen game in front): made but not shown, so it doesn't pop up over the game; Watch slides it in
            if (wasHidden) { new WindowInteropHelper(layer).EnsureHandle(); layer.SlideOut(true); }
            else layer.Show();
            old.Close();
            items.Clear(); // (their visuals belong to the old window: Refresh builds new ones)
            hidden = wasHidden;
            Refresh();
            coverChecked = DateTime.MinValue;
            if (Off) SetOn(false); else Watch();
        }

        public void Start()
        {
            Magnify = Settings.On("magnify", true);
            ReadSettings();
            string kept = Settings.Get("dock_hidden", "");
            if (kept.Length > 0) { hiddenApps.Restore(kept); Settings.Set("dock_hidden", ""); }
            layer = new IconLayer(this);
            layer.Show();
            GlassMenu.Arm(); // (the menus' window, made ahead off screen)
            refreshDebounce = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
            refreshDebounce.Tick += (s, e) => { refreshDebounce.Stop(); Refresh(); };
            Events.Raised += (ev, h) =>
            {
                // Tooltips and menus showing/hiding don't matter; app windows moving, maximizing, opening or closing do.
                // Nor do controls inside a window (WS_CHILD): each one showing or hiding re-read every window
                if ((Native.GetWindowLong(h, Native.GWL_STYLE) & 0x40000000) != 0) return;
                if ((ev == Native.EVENT_OBJECT_SHOW || ev == Native.EVENT_OBJECT_HIDE) && (Native.GetWindowLong(h, Native.GWL_EXSTYLE) & Native.WS_EX_TOOLWINDOW) != 0) return;
                coverChecked = DateTime.MinValue; // check the dock's spot again
                if (ev != Native.EVENT_OBJECT_LOCATIONCHANGE && !refreshDebounce.IsEnabled) refreshDebounce.Start();
                // (once things settle: a window dragged or resized too, but not the mouse pointer, which has no window)
                if (ev != Native.EVENT_OBJECT_LOCATIONCHANGE || h != IntPtr.Zero && Native.IsWindowVisible(h)) { glassSoon.Stop(); glassSoon.Start(); }
            };
            // What's behind the dock changes: its glass is re-read once windows settle after opening, closing, hiding or a
            // focus change, and every 30 s besides (an animated wallpaper). Each read stalls the whole screen for a frame
            // (~47 ms, JankPerf: hidden from capture + 2 DWM flushes): every 3 s was a hitch in every animation on screen
            glassSoon.Tick += (s, e) =>
            {
                glassSoon.Stop();
                if (animating) { glassSoon.Start(); return; } // (not during the dock's own animation: once it ends, not never)
                if (!hidden && Spectrum.ScreenIsOn) layer.Refresh();
            };
            var glassTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
            glassTimer.Tick += (s, e) => { if (!animating && !hidden && Spectrum.ScreenIsOn) layer.Refresh(); };
            glassTimer.Start();
            Catalog.Loaded += Refresh;
            Notify.Changed += Badges;
            // Switching to an app that asked for attention stops its bounce
            Events.Raised += (ev, h) =>
            {
                if (ev != Native.EVENT_SYSTEM_FOREGROUND) return;
                foreach (DockItem i in items) if (i.Attention && i.Wins.Any(w => w.Handle == h)) { i.Attention = false; i.BounceUntil = DateTime.MinValue; }
            };
            var trashTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
            trashTimer.Tick += (s, e) => { if (!hidden && Spectrum.ScreenIsOn) CheckTrash(); }; // (nobody sees it under a game)
            trashTimer.Start();
            // Show/hide: the mouse is checked 5 times a second (cheap); the windows over the dock once a second
            // or right after something changed
            watch = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(200) };
            watch.Tick += (s, e) =>
            {
                // the screen off: once a second, nothing to watch
                if (Spectrum.ScreenIsOn) { if (watch.Interval.TotalMilliseconds >= 1000) watch.Interval = TimeSpan.FromMilliseconds(200); Watch(); }
                else if (watch.Interval.TotalMilliseconds < 1000) watch.Interval = TimeSpan.FromSeconds(1);
            };
            if (!App.ShotMode) watch.Start();
            hoverTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(500) };
            altTimer.Tick += (s, e) => AltTick();
            hoverTimer.Tick += (s, e) =>
            {
                hoverTimer.Stop();
                if (hoverItem == null || hoverItem.Wins.Count == 0 || pressed != null || hidden) return;
                layer.HideLabel();
                Previews.Show(hoverItem, IconRect(hoverItem));
            };
            Refresh();
            CheckTrash(); // (the Trash icon starts empty until this answers)
        }

        // ---------------------------------------------------------- items

        List<string> Pins()
        {
            string saved = Settings.Get("dock_pins", null);
            if (saved != null) return saved.Split('|').Where(p => p.Length > 0).ToList();
            // First run: File Explorer, then the apps pinned to the taskbar, then common ones that are installed
            var pins = new List<string>();
            AppEntry explorer = Catalog.Apps.FirstOrDefault(a => a.Id == "Microsoft.Windows.Explorer");
            if (explorer != null) pins.Add(explorer.Id);
            foreach (string name in new[] { "Google Chrome", "Microsoft Edge", "Spotify", "Discord", "Steam", "WhatsApp", "Slack" })
            {
                AppEntry a = Catalog.Apps.FirstOrDefault(x => string.Equals(x.Name, name, StringComparison.OrdinalIgnoreCase));
                if (a != null && !pins.Contains(a.Id)) pins.Add(a.Id);
                if (pins.Count >= 7) break;
            }
            return pins;
        }

        internal static readonly DockKind[] FixedItems = { DockKind.Apps, DockKind.Mission, DockKind.Games, DockKind.Downloads, DockKind.Control, DockKind.Trash };
        internal static string FixedKey(DockKind kind) { return "dock_fixed_" + kind.ToString().ToLowerInvariant(); }
        internal static string FixedLabel(DockKind kind) { return new DockItem { Kind = kind }.Label; }

        const string AppsToken = "::apps"; // where the Apps grid button sits among the pins

        // The pinned part in the order shown (everything before the first line), then anything just pinned
        // from the right-click menu ("Keep in Dock"), which still sits among the open apps
        public string PinOrder()
        {
            var order = new List<string>();
            bool before = true;
            foreach (DockItem i in items)
            {
                if (i.IsLine) before = false;
                else if (i.Kind == DockKind.Apps && before) order.Add(AppsToken);
                else if (i.Kind == DockKind.App && i.Pinned) order.Add(i.App.Id);
            }
            if (!order.Contains(AppsToken))
            {
                List<string> previous = Pins();
                int marker = previous.IndexOf(AppsToken);
                if (marker >= 0)
                {
                    int at = previous.Take(marker).Select(id => order.IndexOf(id)).Where(i => i >= 0).DefaultIfEmpty(-1).Max() + 1;
                    order.Insert(at, AppsToken);
                }
            }
            return string.Join("|", order);
        }

        void SavePins() { Settings.Set("dock_pins", PinOrder()); }

        // --shot self-check: "Keep in Dock" on an open, unpinned app must end up in the saved order
        public string PinCheck()
        {
            DockItem open = items.SkipWhile(i => !i.IsLine).FirstOrDefault(i => i.Kind == DockKind.App && !i.Pinned);
            if (open == null) return "SKIP dock pin check: no open unpinned app";
            open.Pinned = true;
            bool ok = PinOrder().Split('|').Contains(open.App.Id);
            open.Pinned = false;
            return (ok ? "PASS" : "FAIL") + " dock pin check: Keep in Dock saves " + open.App.Name;
        }

        // macOS order: File Explorer, Apps, pinned apps | open apps that aren't pinned | Control Center, Trash
        public void Refresh()
        {
            if (Catalog.Apps.Count == 0 || dragging) return;
            List<AppWindow> all = KeepHidden(Glass.Windows.List());
            List<AppWindow> wins = all.Where(w => !w.Hidden).ToList(); // (only these open apps: an app hidden to its tray leaves, a pinned one stays plain)
            tucked = all.Where(w => w.Hidden).ToList();
            var wanted = new List<DockItem>();
            List<string> pins = Pins();
            foreach (string id in pins)
            {
                if (id == AppsToken) { wanted.Add(Existing(DockKind.Apps, null, true)); continue; }
                AppEntry a = Catalog.ById(id);
                if (a != null) wanted.Add(Existing(DockKind.App, a, true));
            }
            if (!pins.Contains(AppsToken)) // first run: right after File Explorer
                wanted.Insert(wanted.FindIndex(i => i.Kind == DockKind.App && i.App.Id == "Microsoft.Windows.Explorer") + 1, Existing(DockKind.Apps, null, true));
            int apps = wanted.FindIndex(i => i.Kind == DockKind.Apps); // Mission Control and Games sit right after Apps
            wanted.InsertRange(apps + 1, new[] { Existing(DockKind.Mission, null, true), Existing(DockKind.Games, null, true) });
            var open = new List<DockItem>();
            foreach (AppWindow w in wins)
            {
                if (wanted.Concat(open).Any(i => i.Kind == DockKind.App && Owns(i.App, w))) continue;
                AppEntry a = Catalog.Apps.FirstOrDefault(x => Owns(x, w)) ?? Profile(w) ?? Adhoc(w);
                if (a != null) open.Add(Existing(DockKind.App, a, false));
            }
            wanted.Add(Existing(DockKind.Separator, null, true));
            if (open.Count > 0) { wanted.AddRange(open); wanted.Add(Existing(DockKind.Divider, null, true)); }
            wanted.Add(Existing(DockKind.Downloads, null, true));
            wanted.Add(Existing(DockKind.Control, null, true));
            wanted.Add(Existing(DockKind.Trash, null, true));
            wanted = VisibleItems(wanted, kind => Settings.On(FixedKey(kind), true));
            Assign(wanted, wins, tucked);
            // A launched app showed up: stop bouncing
            foreach (DockItem i in wanted) if (i.Wins.Count > 0 && !i.Attention) i.BounceUntil = DateTime.MinValue;

            int lines = wanted.Count(i => i.IsLine);
            double fit = FitSize(wanted.Count - lines, lines, Side == 0 ? SystemParameters.PrimaryScreenWidth : SystemParameters.WorkArea.Height, Magnify);
            if (fit != IconSize) { Use(fit, Side); Rebuild(); return; } // (a new window at the new size; its Refresh lands here again and goes on)
            bool changed = wanted.Count != items.Count || wanted.Where((w, n) => items[n] != w).Any();
            items.Clear();
            items.AddRange(wanted);
            if (changed) relayout = true;
            foreach (DockItem i in items) if (i.Visual == null) layer.Build(i);
            foreach (DockItem i in items) if (i.Dot != null) i.Dot.Opacity = i.Wins.Count > 0 ? 1 : 0;
            if (changed) layer.Sync(items);
            Badges();
            Kick();
        }

        static List<DockItem> VisibleItems(IEnumerable<DockItem> source, Func<DockKind, bool> enabled)
        {
            var result = new List<DockItem>();
            DockItem separator = null;
            foreach (DockItem item in source)
            {
                if (item.IsLine) { if (result.Count > 0) separator = item; continue; }
                if (item.Kind != DockKind.App && !enabled(item.Kind)) continue;
                if (separator != null) { result.Add(separator); separator = null; }
                result.Add(item);
            }
            return result;
        }

        internal static string FixedCheck()
        {
            var order = new[] { DockKind.Apps, DockKind.Mission, DockKind.Games, DockKind.Separator, DockKind.App,
                DockKind.Divider, DockKind.Downloads, DockKind.Control, DockKind.Trash };
            for (int mask = 0; mask < 64; mask++)
            {
                var visible = VisibleItems(order.Select(k => new DockItem { Kind = k }), k => (mask & (1 << Array.IndexOf(FixedItems, k))) != 0);
                if (visible.Count(x => x.Kind == DockKind.App) != 1 || visible.First().IsLine || visible.Last().IsLine ||
                    visible.Zip(visible.Skip(1), (a, b) => a.IsLine && b.IsLine).Any(x => x) ||
                    FixedItems.Any(k => visible.Any(x => x.Kind == k) != ((mask & (1 << Array.IndexOf(FixedItems, k))) != 0)))
                    return "FAIL dock fixed items";
            }
            return "PASS dock fixed items: all 64 combinations";
        }

        // Apps that hide their window instead of minimizing (to the tray: G-Helper, Discord, Spotify, Steam, WhatsApp)
        // stay in the dock with their dot, as on a Mac, while that window still exists and the app shows no other;
        // clicking shows it again (Windows.Activate). Only windows that were up 4 s or more: not splash screens.
        readonly HiddenApps hiddenApps = new HiddenApps();
        readonly DispatcherTimer glassSoon = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(700) };
        List<AppWindow> KeepHidden(List<AppWindow> wins) { return hiddenApps.Keep(wins); }
        // Kept across a restart (App.Quit saves, Start reads once): a restart forgot every app hidden to the tray
        public void SaveHidden() { Settings.Set("dock_hidden", hiddenApps.Save()); }
        public static string HiddenCheck() { return HiddenApps.Check(); }

        class HiddenApps
        {
            readonly Dictionary<IntPtr, AppWindow> seenWin = new Dictionary<IntPtr, AppWindow>();
            readonly Dictionary<IntPtr, DateTime> seenFrom = new Dictionary<IntPtr, DateTime>(), goneAt = new Dictionary<IntPtr, DateTime>();

            public List<AppWindow> Keep(List<AppWindow> wins)
            {
                DateTime now = DateTime.UtcNow;
                var up = new HashSet<IntPtr>(wins.Select(w => w.Handle));
                foreach (AppWindow w in wins)
                {
                    seenWin[w.Handle] = w; goneAt.Remove(w.Handle);
                    if (!seenFrom.ContainsKey(w.Handle)) seenFrom[w.Handle] = now;
                }
                var hidden = new List<AppWindow>();
                foreach (IntPtr h in seenWin.Keys.ToList())
                {
                    if (up.Contains(h)) continue;
                    // closed, back but left out (cloaked, another desktop), or up under 4 s (a splash screen): forgotten
                    bool splash = !goneAt.ContainsKey(h) && (now - seenFrom[h]).TotalSeconds < 4;
                    if (!Native.IsWindow(h) || Native.IsWindowVisible(h) || splash) { seenWin.Remove(h); seenFrom.Remove(h); goneAt.Remove(h); continue; }
                    if (!goneAt.ContainsKey(h)) goneAt[h] = now; // (refreshes follow window events: it went just now)
                    AppWindow o = seenWin[h];
                    if (wins.Any(w => string.Equals(w.Exe, o.Exe, StringComparison.OrdinalIgnoreCase) && w.Aumid == o.Aumid)) continue; // the app shows another
                    hidden.Add(new AppWindow { Handle = h, Exe = o.Exe, Aumid = o.Aumid, Title = o.Title, Pid = o.Pid, Minimized = true, Hidden = true });
                }
                wins.AddRange(hidden.OrderByDescending(w => goneAt[w.Handle])); // the one up last first
                return wins;
            }

            // "hwnd:pid" of every app hidden now, the one hidden last first
            public string Save()
            {
                return string.Join(";", goneAt.OrderByDescending(g => g.Value).Where(g => Native.IsWindow(g.Key) && !Native.IsWindowVisible(g.Key) && seenWin.ContainsKey(g.Key))
                    .Select(g => g.Key.ToInt64() + ":" + seenWin[g.Key].Pid));
            }

            // Back in as hidden, if the window is still there, still hidden and still the same app's (a reused handle isn't)
            public void Restore(string kept)
            {
                DateTime now = DateTime.UtcNow;
                int n = 0;
                foreach (string part in kept.Split(';'))
                {
                    string[] f = part.Split(':');
                    long hv; int pid, owner;
                    if (f.Length != 2 || !long.TryParse(f[0], out hv) || !int.TryParse(f[1], out pid) || pid == 0) continue;
                    var h = new IntPtr(hv);
                    if (!Native.IsWindow(h) || Native.IsWindowVisible(h)) continue;
                    Native.GetWindowThreadProcessId(h, out owner);
                    if (owner != pid) continue;
                    string exe = Native.ProcessPath(pid);
                    if (exe == null) continue;
                    seenWin[h] = new AppWindow { Handle = h, Exe = exe, Aumid = Native.WindowAumid(h) ?? Native.ProcessAumid(pid), Title = Native.Title(h), Pid = pid };
                    seenFrom[h] = now.AddMinutes(-1); // (not a splash screen)
                    goneAt[h] = now.AddSeconds(-++n); // (the saved order: the one hidden last first)
                }
            }

            // --shot self-check, with throwaway windows far off screen
            public static string Check()
            {
                var k = new HiddenApps();
                var bad = new List<string>();
                Func<HwndSource> win = () => new HwndSource(new HwndSourceParameters("GlassHiddenCheck") { WindowStyle = unchecked((int)0x90000000), PositionX = -20000, PositionY = -20000, Width = 120, Height = 80 });
                Func<HwndSource, string, AppWindow> aw = (s, exe) => new AppWindow { Handle = s.Handle, Exe = exe, Title = "t", Pid = 1 };
                HwndSource a = win(), b = win(), splash = win();
                try
                {
                    k.Keep(new List<AppWindow> { aw(a, "x.exe"), aw(b, "y.exe"), aw(splash, "z.exe") });
                    k.seenFrom[a.Handle] = DateTime.UtcNow.AddSeconds(-10);
                    Native.ShowWindow(a.Handle, 0); Native.ShowWindow(splash.Handle, 0);
                    List<AppWindow> r = k.Keep(new List<AppWindow> { aw(b, "y.exe") });
                    if (!r.Any(w => w.Handle == a.Handle && w.Hidden && w.Minimized && w.Pid == 1)) bad.Add("hidden app dropped");
                    if (r.Any(w => w.Handle == splash.Handle)) bad.Add("splash kept");
                    if (k.Keep(new List<AppWindow> { aw(b, "x.exe") }).Any(w => w.Hidden)) bad.Add("kept beside the app's other window");
                    // across a restart: saved, read back by a new list (a wrong pid isn't)
                    var me = new AppWindow { Handle = a.Handle, Exe = "x.exe", Title = "t", Pid = Native.Pid };
                    k.seenWin[a.Handle] = me;
                    var k2 = new HiddenApps();
                    k2.Restore(k.Save());
                    if (!k2.Keep(new List<AppWindow>()).Any(w => w.Handle == a.Handle && w.Hidden)) bad.Add("forgotten across a restart");
                    var k3 = new HiddenApps();
                    k3.Restore(a.Handle.ToInt64() + ":1");
                    if (k3.seenWin.ContainsKey(a.Handle)) bad.Add("restored a handle now another process's");
                    k.seenWin[a.Handle] = aw(a, "x.exe");
                    Native.ShowWindow(a.Handle, 5);
                    if (k.Keep(new List<AppWindow>()).Any(w => w.Handle == a.Handle)) bad.Add("kept while visible but not listed");
                    Native.ShowWindow(a.Handle, 0);
                    k.goneAt[a.Handle] = DateTime.UtcNow; k.seenWin[a.Handle] = aw(a, "x.exe"); k.seenFrom[a.Handle] = DateTime.UtcNow.AddSeconds(-10);
                    a.Dispose();
                    if (k.Keep(new List<AppWindow>()).Any()) bad.Add("kept after closing");
                }
                finally { a.Dispose(); b.Dispose(); splash.Dispose(); }
                return bad.Count == 0 ? "PASS dock keeps tray-hidden apps (not splashes, closed or shown-elsewhere windows), across a restart too" : "FAIL dock hidden apps: " + string.Join(", ", bad);
            }
        }

        // macOS-style red dot on apps with notifications still in the list (Windows' list, which Glass reads)
        void Badges()
        {
            bool fresh = (DateTime.UtcNow - startedAt).TotalSeconds > 10 && !hidden && Motion.Rich("bell"); // (what's waiting at start isn't new)
            foreach (DockItem i in items)
            {
                if (i.Badge == null) continue;
                int count = Notify.Current.Count(n => n.Aumid != null && i.App.Matches(null, n.Aumid));
                bool want = count > 0;
                if (want) i.BadgeCount.Text = count > 99 ? "99+" : count.ToString();
                bool came = want && i.Badge.Opacity == 0;
                i.Badge.BeginAnimation(UIElement.OpacityProperty, null);
                i.Badge.Opacity = want ? 1 : 0;
                if (!came || !fresh) continue;
                // a new notification: the app's icon rings like a bell and its badge pops in (2nd: only the badge pops)
                if (Motion.Style("bell") == 1) { Motion.Swell(i.Badge, "bell", 320, 0, 1.3, 1); continue; }
                UIElement face = Face(i);
                if (face != null) Motion.Swing(face, "bell", 700, 0, 18, -14, 10, -6, 3, 0);
                Motion.Pop(i.Badge, "bell", 0, 300, 200);
            }
        }

        readonly DateTime startedAt = DateTime.UtcNow;
        static UIElement Face(DockItem i) { var g = i.Visual as Panel; return g != null && g.Children.Count > 0 ? g.Children[0] : null; } // the icon, without the dot

        // Trash: squashes when something is dropped in, shakes when it's emptied (Settings > Animations "Trash")
        void TrashFx(DockItem it, bool emptied)
        {
            UIElement face = Face(it);
            if (face == null || hidden || !Motion.Rich("trash")) return;
            if (emptied) Motion.Shake(face, "trash", 420); else Motion.Squash(face, "trash", 450);
        }

        DockItem Existing(DockKind kind, AppEntry app, bool pinned)
        {
            DockItem i = items.FirstOrDefault(x => x.Kind == kind && (kind != DockKind.App || x.App.Id == app.Id));
            if (i == null) i = new DockItem { Kind = kind, App = app };
            i.Pinned = pinned;
            return i;
        }

        // Like Windows' taskbar, windows group by AppUserModelID: a window with an ID of its own (each Chrome profile has
        // one) is a separate item even though its exe matches. Apps known only by path have no ID to compare: by exe.
        static bool Owns(AppEntry a, AppWindow w)
        {
            if (!a.Matches(w.Exe, w.Aumid)) return false;
            string id = a.Aumid ?? (a.Id.Contains("\\") ? null : a.Id);
            return w.Aumid == null || id == null || string.Equals(id, w.Aumid, StringComparison.OrdinalIgnoreCase);
        }

        // --shot self-check for Owns: Chrome's profile windows split off, path-only apps still group by exe
        public static string OwnsCheck()
        {
            const string exe = @"C:\x\chrome.exe";
            var chrome = new AppEntry { Id = "Chrome", Exe = exe };
            var steam = new AppEntry { Id = @"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Steam\Steam.exe", Exe = @"C:\s\steam.exe" };
            bool ok = Owns(chrome, new AppWindow { Exe = exe, Aumid = "Chrome" }) && !Owns(chrome, new AppWindow { Exe = exe, Aumid = "Chrome.Profile1" })
                && Owns(chrome, new AppWindow { Exe = exe }) && Owns(steam, new AppWindow { Exe = steam.Exe, Aumid = "Valve.Steam" })
                && Owns(new AppEntry { Id = "Chrome.Profile1", Aumid = "Chrome.Profile1", Exe = exe }, new AppWindow { Exe = exe, Aumid = "Chrome.Profile1" });
            return (ok ? "PASS" : "FAIL") + " dock grouping check: Chrome profile windows get their own item";
        }

        // A window with its own ID whose app is installed under another one (a Chrome profile): its own item, with the
        // name and badged icon the app gave that window (what Windows' taskbar shows), else its window icon
        AppEntry Profile(AppWindow w)
        {
            if (w.Aumid == null) return null;
            DockItem had = items.FirstOrDefault(i => i.Kind == DockKind.App && i.App.Id == w.Aumid);
            if (had != null) return had.App;
            AppEntry app = Catalog.Find(w.Exe, null);
            if (app == null) return null;
            string name = Native.WindowProp(w.Handle, 4);
            return new AppEntry { Name = name != null && !name.StartsWith("@") ? name : app.Name, Id = w.Aumid, Aumid = w.Aumid, Exe = w.Exe, Icon = OwnIcon(w.Handle) };
        }

        static ImageSource OwnIcon(IntPtr h)
        {
            string res = Native.WindowProp(h, 3); // "path,index"
            if (res != null)
            {
                int c = res.LastIndexOf(',');
                ImageSource img = Icons.Get(c > 0 ? res.Substring(0, c) : res, 256);
                if (img != null) return img;
            }
            IntPtr icon;
            if (Native.SendMessageTimeout(h, 0x7F, (IntPtr)1, IntPtr.Zero, 2, 100, out icon) == IntPtr.Zero || icon == IntPtr.Zero) // WM_GETICON big, SMTO_ABORTIFHUNG
                icon = Native.GetClassLongPtr(h, -14); // GCLP_HICON
            if (icon == IntPtr.Zero) return null;
            try
            {
                BitmapSource bs = Imaging.CreateBitmapSourceFromHIcon(icon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                bs.Freeze();
                return bs;
            }
            catch { return null; }
        }

        static readonly Dictionary<string, string> adhocNames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

        // An open app that isn't in Start's list (portable apps): show it by its exe
        static AppEntry Adhoc(AppWindow w)
        {
            if (w.Exe == null) return null;
            string name;
            if (!adhocNames.TryGetValue(w.Exe, out name)) // (read once: every Refresh asked again, during the launch bounce too)
            {
                name = System.IO.Path.GetFileNameWithoutExtension(w.Exe);
                try
                {
                    var info = System.Diagnostics.FileVersionInfo.GetVersionInfo(w.Exe);
                    if (!string.IsNullOrWhiteSpace(info.FileDescription)) name = info.FileDescription.Trim();
                }
                catch { }
                if (adhocNames.Count > 100) adhocNames.Clear();
                adhocNames[w.Exe] = name;
            }
            return new AppEntry { Name = name, Id = w.Exe, Exe = w.Exe };
        }

        void CheckTrash()
        {
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                var info = new SHQUERYRBINFO { cbSize = System.Runtime.InteropServices.Marshal.SizeOf(typeof(SHQUERYRBINFO)) };
                if (Native.SHQueryRecycleBin(null, ref info) != 0) return;
                long n = info.i64NumItems;
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => TrashCount(n)));
            });
        }

        public bool TrashFull { get { return trashCount > 0; } }

        void TrashCount(long count)
        {
            bool was = trashCount > 0, now = count > 0;
            if (trashCount >= 0 && was == now) { trashCount = count; return; }
            trashCount = count;
            DockItem t = items.FirstOrDefault(i => i.Kind == DockKind.Trash);
            if (t != null && t.Icon != null) t.Icon.Source = layer.TrashIcon(now);
        }

        // ---------------------------------------------------------- hide when covered or fullscreen

        void Watch()
        {
            if (PresentationSource.FromVisual(layer) == null || Off) return; // closed (Glass is being stopped) or switched off
            DateTime now = DateTime.UtcNow;
            bool full = Glass.Focus.Fullscreen();
            RECT spot = layer.Spot();
            if (!full && (now - coverChecked).TotalSeconds >= 1)
            {
                covered = Covered(spot);
                coverChecked = now;
            }
            POINT p;
            Native.GetCursorPos(out p);
            // The mouse at the very screen edge under the dock, or still over it, keeps it up for a moment
            bool wanted, over;
            if (Side == 0)
            {
                wanted = p.Y >= spot.Bottom - 2 && p.X >= spot.Left && p.X <= spot.Right;
                over = p.Y >= spot.Top && p.X >= spot.Left && p.X <= spot.Right;
            }
            else
            {
                bool along = p.Y >= spot.Top && p.Y <= spot.Bottom;
                // (bounded on the far side too: a screen beside this one starts right past the edge)
                wanted = along && (Side < 0 ? p.X >= spot.Left && p.X <= spot.Left + 1 : p.X >= spot.Right - 2 && p.X < spot.Right);
                over = along && p.X >= spot.Left && p.X < spot.Right;
            }
            DragHover(p, over && !full && !hidden, now);
            if (!full && (wanted || (over && !hidden) || hovering || Previews.IsOpen)) keepUntil = now.AddSeconds(0.8);
            bool hide = full || (covered && now > keepUntil);
            if (hide == hidden) return;
            hidden = hide;
            if (hide) { Previews.CloseAll(); layer.SlideOut(full); }
            else { layer.SlideIn(); Kick(); }
        }

        // ---------------------------------------------------------- files dragged onto the dock

        bool dragHover;
        DockItem springItem;
        DateTime springSince;

        // Windows sends an admin window nothing while a file is dragged over it (only the drop), so the dock watches
        // the mouse itself: button held over the dock, not on our own icon, no window being moved = a drag.
        // The icon under it magnifies; held ~1 s over a running app, that app's window comes forward (macOS spring-loading)
        void DragHover(POINT p, bool over, DateTime now)
        {
            bool drag = over && pressed == null && !layer.IsMouseOver && (Native.GetAsyncKeyState(1) & 0x8000) != 0 && !Native.MovingWindow();
            if (!drag)
            {
                if (dragHover) { dragHover = false; springItem = null; watch.Interval = TimeSpan.FromMilliseconds(200); MouseGone(); }
                return;
            }
            if (!dragHover) { dragHover = true; watch.Interval = TimeSpan.FromMilliseconds(40); }
            double x = layer.CanvasAlong(p);
            MouseAt(x);
            DockItem it = At(x);
            if (it != springItem) { springItem = it; springSince = now; }
            else if (it != null && it.Kind == DockKind.App && it.Wins.Count > 0 && (now - springSince).TotalSeconds >= 1)
            {
                springSince = DateTime.MaxValue; // once per hover
                AppWindow sw = it.Wins.FirstOrDefault(aw => !aw.Hidden); // (never a tray-hidden one: shown from outside it froze, and a hover doesn't start apps)
                if (sw != null) Glass.Windows.Activate(sw.Handle);
            }
        }

        DockItem At(double x) { return items.FirstOrDefault(i => !i.IsLine && Math.Abs(i.X - x) <= Width(i, i.Scale) / 2); }

        // Dropped on an app: opened with it (started as you, not admin); on Trash: moved to the Recycle Bin (undoable)
        public void DropFiles(double x, List<string> files)
        {
            DockItem it = At(x);
            if (it == null || files.Count == 0) return;
            if (it.Kind == DockKind.Trash)
            {
                DragOut.Trash(files); // recycled as you, not as admin (DragOut.cs)
                TrashFx(it, false);
                var later = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
                later.Tick += (s, e) => { later.Stop(); CheckTrash(); }; // the full-bin picture
                later.Start();
                return;
            }
            if (it.Kind != DockKind.App || it.App.Aumid != null) return; // Store apps can't be handed a file by path
            // The running copy's exe first (shortcuts like Discord's point at Update.exe, which isn't the app)
            string exe = it.Wins.Select(w => w.Exe).FirstOrDefault(e => e != null) ?? it.App.Exe;
            if (exe == null || System.IO.Path.GetFileName(exe).Equals("Update.exe", StringComparison.OrdinalIgnoreCase)) { Log.Write("drop: no program file for " + it.App.Name); return; }
            Native.RunAsUser(exe, string.Join(" ", files.Select(Native.Quote)));
            if (it.Wins.Count == 0) { LaunchBounce(it); Kick(); }
        }

        // Any app window on top of the dock's spot (maximized windows always are)
        public static bool Covered(RECT spot)
        {
            return Widgets.AppWindows().Any(r => r.Right > spot.Left && r.Left < spot.Right && r.Bottom > spot.Top && r.Top < spot.Bottom); // (the app-window filter is shared with the widgets' shading)
        }

        // ---------------------------------------------------------- magnification / bounce frame loop

        public void MouseAt(double x)
        {
            mouseX = x;
            hovering = true;
            if (pressed != null && !dragging && pressed.Movable && Math.Abs(x - pressX) > 8 && Mouse.LeftButton == MouseButtonState.Pressed)
            {
                dragging = true;
                layer.HideLabel();
            }
            if (dragging) Drag(x);
            if (dragging && pressed.Kind == DockKind.App && pressed.Visual != null) pressed.Visual.Opacity = OffDock() ? 0.35 : 1; // (let go now: it goes)
            Kick();
        }

        // The mouse well away from the dock (past the room it keeps for magnifying), across from its screen edge
        bool OffDock()
        {
            POINT p;
            Native.GetCursorPos(out p);
            RECT s = layer.Spot();
            double far = (Dock.PillHeight + 40 * Unit) * layer.Dpi;
            return Side == 0 ? p.Y < s.Bottom - far : Side < 0 ? p.X > s.Left + far : p.X < s.Right - far;
        }

        // A little cloud where an icon was dragged off the dock (macOS's "poof"), 360 ms
        void Puff()
        {
            if (Theme.ReduceMotion) return;
            POINT p;
            Native.GetCursorPos(out p);
            double dpi = layer.Dpi, size = 110;
            if (puff == null) // (one window, made once and parked off screen between puffs)
            {
                puff = new Window { WindowStyle = WindowStyle.None, AllowsTransparency = true, Background = Brushes.Transparent, ShowInTaskbar = false, Topmost = true, ShowActivated = false, Focusable = false, IsHitTestVisible = false, ResizeMode = ResizeMode.NoResize, Width = size, Height = size, Left = -30000, Top = -30000, Content = new Canvas { Width = size, Height = size } };
                puff.Show();
            }
            var w = puff;
            var c = (Canvas)w.Content;
            c.Children.Clear();
            w.Left = p.X / dpi - size / 2; w.Top = p.Y / dpi - size / 2;
            var rnd = new Random();
            var t = TimeSpan.FromMilliseconds(360);
            for (int n = 0; n < 7; n++)
            {
                double a = n * Math.PI * 2 / 7 + rnd.NextDouble() * 0.5, d = 16 + rnd.NextDouble() * 10, r = 13 + rnd.NextDouble() * 7;
                var move = new TranslateTransform();
                var grow = new ScaleTransform(0.4, 0.4);
                var tg = new TransformGroup(); tg.Children.Add(grow); tg.Children.Add(move);
                var e = new Ellipse { Width = 2 * r, Height = 2 * r, Fill = new SolidColorBrush(Color.FromArgb(215, 235, 235, 240)), RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = tg };
                Canvas.SetLeft(e, size / 2 - r);
                Canvas.SetTop(e, size / 2 - r);
                c.Children.Add(e);
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(0, Math.Cos(a) * d, t) { EasingFunction = ease });
                move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, Math.Sin(a) * d, t) { EasingFunction = ease });
                grow.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.4, 1.2, t) { EasingFunction = ease });
                grow.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.4, 1.2, t) { EasingFunction = ease });
                e.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(1, 0, t) { EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseIn } });
            }
            var done = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(420) };
            done.Tick += (s, e) => { done.Stop(); if (c.Children.Count > 0 && ((UIElement)c.Children[0]).Opacity <= 0.01) { w.Left = -30000; c.Children.Clear(); } };
            done.Start();
        }
        Window puff;

        // ---------------------------------------------------------- drag to rearrange (pinned part only)

        DockItem pressed;
        double pressX;
        bool dragging;

        // The icon lost the mouse without the release reaching it (a window took the front mid-press or mid-drag): finish
        // as if let go (a stuck drag stopped every dock refresh until the next click). Runs after a normal release's Click.
        public void Released(DockItem it)
        {
            if (dragging) Drop();
            else if (pressed == it) { pressed = null; Kick(); }
        }

        public void Press(DockItem it, double x) { pressed = it; pressX = x; dragging = false; hoverTimer.Stop(); Previews.CloseAll(); if (Theme.IPhone) Kick(); } // (iPhone style: it sinks under the press)

        // ---------------------------------------------------------- hover previews (Previews.cs)

        DockItem hoverItem;
        DispatcherTimer hoverTimer;

        // The mouse reached an icon: previews after a short hover, or at once while another app's are open.
        // True = previews shown (the name label stays hidden)
        public bool Hover(DockItem it)
        {
            hoverItem = it;
            hoverTimer.Stop();
            Jump(it, 0); // read its jump list now, so a right-click finds it ready
            bool has = it.Kind == DockKind.App && it.Wins.Any(w => !w.Hidden) && pressed == null; // (a hidden window has no picture)
            if (has) altTimer.Start();
            if (has && AltDown() && !Previews.IsOpen) { Previews.Show(it, IconRect(it)); return true; }
            if (Previews.IsOpen)
            {
                if (has) { Previews.Show(it, IconRect(it)); return true; }
                Previews.CloseAll();
            }
            else if (has) hoverTimer.Start();
            return false;
        }

        public void Unhover(DockItem it) { if (hoverItem == it) { hoverItem = null; hoverTimer.Stop(); altTimer.Stop(); } }

        // Hold Alt over an open app's icon: all its windows show at once (no wait for the hover delay)
        readonly DispatcherTimer altTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(60) };
        static bool AltDown() { return (Native.GetAsyncKeyState(0x12) & 0x8000) != 0; }
        void AltTick()
        {
            if (hoverItem == null || hidden || pressed != null) { altTimer.Stop(); return; }
            if (!AltDown() || Previews.IsOpen) return;
            altTimer.Stop();
            layer.HideLabel();
            Previews.Show(hoverItem, IconRect(hoverItem));
        }

        // A preview was clicked: that window comes forward (flying out of the dock if it was minimized)
        public void Open(DockItem it, AppWindow w)
        {
            if (!w.Hidden && Native.IsIconic(w.Handle) && MinimizeFx.Enabled) MinimizeFx.RestoreFromDock(w.Handle, IconRect(it)); // (minimized, then hidden to the tray: the tray's way, not the genie)
            else Glass.Windows.Activate(w.Handle, w.Hidden); // (a tray-hidden one comes back as from the icon: Core.cs)
        }

        // A window flashed (Windows' "needs attention", like an orange taskbar button): its app bounces, macOS-style
        public void Attention(IntPtr h)
        {
            if (h == Native.GetForegroundWindow()) return;
            DockItem it = items.FirstOrDefault(i => i.Kind == DockKind.App && i.Wins.Any(w => w.Handle == h));
            if (it == null) return;
            it.Attention = true;
            it.Launch = false;
            it.BounceFrom = DateTime.UtcNow;
            it.BounceUntil = it.BounceFrom.AddSeconds(0.62); // one soft hop (it was 8 s of hopping); the dot stays until you switch to it
            // Not while the dock is hidden (a game in front): an 8 s animation redrew the hidden dock every frame and
            // could knock the game out of fullscreen when Discord & co. flashed. It still shows the dot when the dock returns.
            if (!hidden) Kick();
        }

        public void ApplyTint() { layer.ApplyTint(); }
        public void ApplyColour(bool glide) { layer.ApplyColour(glide); } // Settings > General "Glass colour"

        // --shot: the Downloads stack open
        public void StackForShot() { DockItem it = items.FirstOrDefault(i => i.Kind == DockKind.Downloads); if (it != null) Stack.Toggle(IconRect(it)); }

        // --shot: previews of the first app with windows; false if none is open
        public bool PreviewForShot()
        {
            DockItem it = items.FirstOrDefault(i => i.Kind == DockKind.App && i.Wins.Count > 0);
            if (it == null) return false;
            Previews.Show(it, IconRect(it));
            return true;
        }

        // The dragged icon goes where the mouse is among the pinned ones; the others make room
        void Drag(double x)
        {
            var rest = items.Where(i => i != pressed).ToList();
            int line = rest.FindIndex(i => i.IsLine), to = 0;
            while (to < line && rest[to].X < x) to++;
            rest.Insert(to, pressed);
            if (!rest.SequenceEqual(items)) { items.Clear(); items.AddRange(rest); relayout = true; }
        }

        // Let go: whatever is in front of the first line is pinned, in that order
        void Drop()
        {
            if (pressed.Visual != null) pressed.Visual.Opacity = 1;
            bool off = pressed.Kind == DockKind.App && OffDock();
            if (off) Puff(); // dragged off the dock: no longer kept there (an open app moves to the open part)
            if (pressed.Kind == DockKind.App) pressed.Pinned = !off;
            dragging = false;
            pressed = null;
            relayout = true; // (the dropped icon glides from the mouse into its slot)
            SavePins();
            Refresh();
        }
        public void MouseGone() { hovering = false; layer.HideLabel(); Kick(); }

        void Kick()
        {
            if (animating || hidden) return; // (SlideIn kicks it again)
            animating = true;
            lastRender = TimeSpan.Zero;
            CompositionTarget.Rendering += Frame;
        }

        // Opening an app: it bounces until its window appears (Refresh stops it); picked look: decaying hops, at most 5 s
        static void LaunchBounce(DockItem it)
        {
            it.Launch = true;
            it.BounceFrom = DateTime.UtcNow;
            it.BounceUntil = !Motion.On("dock_launch") ? DateTime.MinValue : it.BounceFrom.AddSeconds(Motion.Rich("dock_launch") ? 5 : 8);
        }

        void Frame(object s, EventArgs e)
        {
            if (hidden) { CompositionTarget.Rendering -= Frame; animating = false; return; } // (behind a game: no redraws)
            DateTime now = DateTime.UtcNow;
            // dt from the frame's own clock: DateTime moves in 15.6 ms steps (frames of 0 and 31 ms: magnification juddered)
            TimeSpan rt = ((RenderingEventArgs)e).RenderingTime;
            if (rt == lastRender) return; // (called twice for one frame)
            double dt = lastRender == TimeSpan.Zero ? 1 / 60.0 : Math.Min(0.05, (rt - lastRender).TotalSeconds);
            lastRender = rt;
            double k = 1 - Math.Exp(-dt * 20);
            // magnify, the picked look: 1.32x at most, a raised-cosine falloff over ~3.5 icons (wider and gentler than b29's
            // 2.5), following in ~120 ms; off: it jumps. Only transforms move (layer.Place), no layout
            bool richMag = Motion.Rich("dock_magnify"), richHop = Motion.Rich("dock_launch");
            double maxScale = richMag ? 1.32 : MaxScale, radius = richMag ? 3.5 * Slot : Radius;
            double km = !Motion.On("dock_magnify") ? 1 : richMag ? 1 - Math.Exp(-dt * 25 * Motion.Speed("dock_magnify")) : k;
            bool moving = false;

            // Where each icon sits with no magnification (to measure distance from the mouse)
            double x0 = 0;
            var baseCenters = new double[items.Count];
            for (int n = 0; n < items.Count; n++) { double w = Width(items[n], 1); baseCenters[n] = x0 + w / 2; x0 += w; }
            double baseTotal = x0;
            double layerCenter = layer.Length / 2;
            double mouseRel = mouseX - (layerCenter - baseTotal / 2);

            for (int n = 0; n < items.Count; n++)
            {
                DockItem it = items[n];
                double target = 1;
                if (hovering && Magnify && !it.IsLine)
                {
                    double d = Math.Abs(mouseRel - baseCenters[n]);
                    if (d < radius) target = 1 + (maxScale - 1) * (richMag ? (1 + Math.Cos(d / radius * Math.PI)) / 2 : Math.Pow(Math.Cos(d / radius * Math.PI / 2), 2));
                }
                if (Theme.IPhone && it == held) target = 1.16; // (its menu is open: it lifts out, see Hold)
                else if (Theme.IPhone && it == pressed && !dragging) target *= 0.9;
                it.Scale += (target - it.Scale) * km;
                if (Math.Abs(target - it.Scale) > 0.002) moving = true; else it.Scale = target;

                double lift = 0;
                if (it.BounceUntil > now && !Theme.ReduceMotion)
                {
                    double t = (now - it.BounceFrom).TotalSeconds;
                    lift = (it.Launch && richHop ? Motion.Hop(t) : Math.Abs(Math.Sin(t * Math.PI / 0.62))) * (it.Attention ? 13 : 20) * Unit;
                    moving = true;
                }
                else if (it == held) { double up = 8 * Unit; lift = it.Lift + (up - it.Lift) * k; if (Math.Abs(up - lift) > 0.3) moving = true; else lift = up; }
                else if (it.Lift > 0.3) { lift = it.Lift * (1 - k); moving = true; } // (stopped mid-air: lands)
                it.Lift = lift;
            }

            double total = items.Sum(i => Width(i, i.Scale));
            double x = layerCenter - total / 2;
            foreach (DockItem it in items)
            {
                double w = Width(it, it.Scale);
                double tx = x + w / 2;
                if (relayout && it.X != 0) it.Shift = it.X - tx; // its place changed (an icon came, went or was dragged past): glide from where it is
                else it.Shift *= 1 - k;
                if (Math.Abs(it.Shift) < 0.3) it.Shift = 0; else moving = true;
                it.X = tx + it.Shift;
                x += w;
            }
            relayout = false;
            if (dragging) pressed.X = mouseX; // the dragged icon follows the mouse
            layer.Place(items);
            layer.Pill(total + Pad * 2);
            if (!moving) { CompositionTarget.Rendering -= Frame; animating = false; } // (it ran every frame while the mouse rested on the dock)
        }

        static double Width(DockItem i, double scale) { return i.IsLine ? SepWidth : Slot * scale; }

        // ---------------------------------------------------------- clicks

        // Each app item's open and tray-hidden windows
        static void Assign(IEnumerable<DockItem> its, List<AppWindow> wins, List<AppWindow> hidden)
        {
            foreach (DockItem i in its)
            {
                i.Wins = i.Kind == DockKind.App ? wins.Where(w => Owns(i.App, w)).ToList() : new List<AppWindow>();
                i.Tucked = i.Kind == DockKind.App ? hidden.Where(w => Owns(i.App, w)).ToList() : new List<AppWindow>();
            }
        }

        // The windows apps have hidden to their tray (last Refresh): the Apps grid and Spotlight show those the tray's way too
        static List<AppWindow> tucked = new List<AppWindow>();
        internal static IntPtr TuckedWindow(AppEntry a) { AppWindow w = tucked.FirstOrDefault(x => Owns(a, x) && alive(x.Handle)); /* (quit from its tray since the last Refresh: started normally) */ return w == null ? IntPtr.Zero : w.Handle; }
        internal static Action<IntPtr, bool> activate = (h, relaunch) => Glass.Windows.Activate(h, relaunch); // (the self-check swaps it)
        internal static Func<IntPtr, bool> alive = Native.IsWindow; // (the self-check's stand-in windows aren't real)

        // An app with no open window but one hidden to its tray: shown the tray's way (a double-click on its icon, at most one
        // fresh start: Core.cs), never started as a new copy
        static bool ShowTucked(DockItem it)
        {
            if (it.Wins.Count > 0 || it.Tucked.Count == 0) return false;
            activate(it.Tucked[0].Handle, true);
            return true;
        }

        // Self-check (--desktop check): a window hidden to the tray isn't open (no dot or preview; an unpinned app leaves); its
        // pinned icon, the Apps grid and Spotlight all show it through the tray path
        internal static string TrayHiddenCheck()
        {
            var x = new AppEntry { Name = "x", Id = "C:\\check\\x.exe", Exe = "C:\\check\\x.exe" };
            var y = new AppEntry { Name = "y", Id = "C:\\check\\y.exe", Exe = "C:\\check\\y.exe" };
            var a = new AppWindow { Handle = new IntPtr(0x10), Exe = x.Exe, Title = "a" };
            var b = new AppWindow { Handle = new IntPtr(0x20), Exe = y.Exe, Title = "b", Hidden = true, Minimized = true };
            var all = new List<AppWindow> { a, b };
            List<AppWindow> wins = all.Where(w => !w.Hidden).ToList(), hid = all.Where(w => w.Hidden).ToList();
            var pinned = new DockItem { Kind = DockKind.App, App = y, Pinned = true };
            Assign(new[] { pinned }, wins, hid);
            var bad = new List<string>();
            if (wins.Any(w => Owns(y, w))) bad.Add("unpinned tray app still listed as open");
            if (pinned.Wins.Count != 0 || pinned.Bubble.Contains("window")) bad.Add("pinned tray app shown running");
            if (pinned.Tucked.Count != 1) bad.Add("pinned icon lost its hidden window");
            var calls = new List<string>();
            var was = activate; var wasAlive = alive; bool saveWas = Settings.NoSave; var kept = tucked; alive = h => true;
            activate = (h, r) => calls.Add(h.ToInt64().ToString("X") + (r ? " tray" : " plain"));
            Settings.NoSave = true; // (Launch counts the use)
            try
            {
                if (!ShowTucked(pinned)) bad.Add("dock click didn't take the tray path");
                tucked = hid;
                Catalog.Launch(y); // (the Apps grid and Spotlight)
            }
            finally { activate = was; alive = wasAlive; Settings.NoSave = saveWas; tucked = kept; }
            string seq = string.Join(", ", calls);
            if (seq != "20 tray, 20 tray") bad.Add("activations " + seq);
            return (bad.Count == 0 ? "PASS" : "FAIL") + " dock and tray-hidden apps: closed to the tray, no dot; icon, Apps grid and Spotlight show it the tray's way" + (bad.Count == 0 ? "" : ": " + string.Join("; ", bad));
        }

        public void Click(DockItem it)
        {
            if (dragging) { Drop(); return; }
            pressed = null;
            Kick(); // (a pressed-in icon springs back)
            switch (it.Kind)
            {
                case DockKind.Apps: App.Launchpad.Toggle(); return;
                case DockKind.Control: ControlCenter.Toggle(); return;
                case DockKind.Trash: Catalog.Open("shell:RecycleBinFolder"); return;
                case DockKind.Mission: MissionControl.Toggle(); return;
                case DockKind.Games: GamesWindow.Toggle(); return;
                case DockKind.Downloads: Stack.Toggle(IconRect(it)); return;
                case DockKind.Separator: case DockKind.Divider: return;
            }
            if (ShowTucked(it)) return;
            if (it.Wins.Count == 0)
            {
                LaunchBounce(it);
                Kick();
                if (it.App.Id == it.App.Exe) Catalog.Open(it.App.Exe); else Catalog.Launch(it.App);
                return;
            }
            AppWindow top = it.Wins[0]; // EnumWindows lists front-most first
            // The app in front: a click puts its window away (as Windows' taskbar does); it flies into the icon
            IntPtr front = Native.GetForegroundWindow();
            if (!top.Minimized && !top.Hidden && it.Wins.Any(w => w.Handle == front)) { Glass.Windows.Minimize(front); return; }
            if (it.Wins.All(w => w.Minimized) && !top.Hidden && MinimizeFx.Enabled) { MinimizeFx.RestoreFromDock(top.Handle, IconRect(it)); return; }
            Glass.Windows.Activate(top.Handle, top.Hidden); // (a tray-hidden app: relaunched to show it, Core.cs)
        }

        public void Menu(DockItem it)
        {
            Previews.CloseAll();
            var rows = new List<GlassMenu.Row>();
            if (it.Kind == DockKind.Trash)
            {
                rows.Add(new GlassMenu.Row("Open", () => Catalog.Open("shell:RecycleBinFolder")));
                rows.Add(new GlassMenu.Row("Empty Trash…", () => { if (Native.SHEmptyRecycleBin(IntPtr.Zero, null, 0) == 0) TrashFx(it, true); })); // Windows asks to confirm
            }
            else if (it.Kind == DockKind.Apps)
            {
                rows.Add(new GlassMenu.Row("Open Apps", () => App.Launchpad.Toggle()));
                rows.Add(new GlassMenu.Row("Spotlight", () => App.Spotlight.Toggle()));
            }
            else if (it.Kind == DockKind.App)
            {
                // The app: its icon, name, "2 windows · 640 MB"
                rows.Add(GlassMenu.Row.App(it.Icon != null ? it.Icon.Source : null, it.Label, it.Wins));
                // Like the taskbar's jump list: the app's recent documents, then its tasks (read off the UI thread, see Jump)
                List<JumpItem> jump = Jump(it, 100) ?? new List<JumpItem>();
                foreach (bool task in new[] { false, true })
                {
                    if (!jump.Any(j => j.Task == task)) continue;
                    rows.Add(GlassMenu.Row.Line);
                    if (!task) rows.Add(GlassMenu.Row.Title("Recent"));
                    foreach (JumpItem j in jump.Where(j => j.Task == task))
                    {
                        JumpItem item = j;
                        rows.Add(new GlassMenu.Row(Short(j.Name), () => JumpLists.Run(item)) { Icon = j.Icon });
                    }
                }
                if (it.Wins.Count > 1)
                {
                    rows.Add(GlassMenu.Row.Line);
                    rows.Add(GlassMenu.Row.Title("Windows"));
                    foreach (AppWindow w in it.Wins.Take(8))
                    {
                        AppWindow win = w;
                        rows.Add(new GlassMenu.Row(Short(win.Title), () => Glass.Windows.Activate(win.Handle, win.Hidden)));
                    }
                }
                bool listed = Catalog.ById(it.App.Id) != null; // not so for items made from a window (Chrome profiles): nothing to launch or pin
                JumpItem ownNew = it.Wins.Count > 0 ? jump.FirstOrDefault(j => j.Task && j.Name.IndexOf("new window", StringComparison.OrdinalIgnoreCase) >= 0) : null; // (Chrome's own)
                var chips = new List<GlassMenu.Row>();
                if (ownNew != null) chips.Add(new GlassMenu.Row("New Window", () => JumpLists.Run(ownNew)));
                else if (listed || it.App.Id == it.App.Exe)
                    chips.Add(new GlassMenu.Row(it.Wins.Count > 0 ? "New Window" : "Open", () => { if (it.App.Id == it.App.Exe) Catalog.Open(it.App.Exe); else Catalog.Launch(it.App); }));
                if (it.Wins.Count > 0)
                {
                    chips.Add(new GlassMenu.Row("Hide", () => { foreach (AppWindow w in it.Wins) Glass.Windows.Minimize(w.Handle); }));
                    chips.Add(new GlassMenu.Row("Quit", () => { foreach (AppWindow w in it.Wins) Glass.Windows.Close(w.Handle); }) { Danger = true }); // (asks to save, like closing each)
                }
                rows.Add(GlassMenu.Row.Line);
                rows.Add(GlassMenu.Row.Buttons(chips));
                // Options ›: Keep in Dock, Open at Login, Show in Explorer, the rest; Force Quit for one that hangs
                var options = new List<GlassMenu.Row>();
                if (listed)
                {
                    options.Add(new GlassMenu.Row("Keep in Dock" + (it.Pinned ? "\t✓" : ""), () => { it.Pinned = !it.Pinned; SavePins(); Refresh(); }));
                    string login = it.App == null || string.IsNullOrEmpty(it.App.Parsing) ? null : DesktopMenu.LoginShortcut(it.App.Name);
                    if (login != null)
                        options.Add(new GlassMenu.Row("Open at Login" + (System.IO.File.Exists(login) ? "\t✓" : ""), () =>
                        {
                            DesktopMenu.OpenAtLogin(it.App.Parsing, it.App.Name, !System.IO.File.Exists(login)); // (made as you, not as admin)
                        }));
                    var more = new List<GlassMenu.Row>();
                    AppMenu.DockRows(more, it.App);
                    foreach (GlassMenu.Row m in more) if (m.Text == "Open file location") m.Text = "Show in Explorer";
                    options.AddRange(more.OrderBy(m => m.Text == "Show in Explorer" ? 0 : 1));
                }
                // Not File Explorer (the shell itself) or a suspended Store app (its process isn't known)
                var owners = it.Wins.Where(w => w.Pid > 0 && w.Exe != null && !w.Exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase)).Select(w => w.Pid).ToList();
                if (owners.Count > 0) { options.Add(GlassMenu.Row.Line); options.Add(new GlassMenu.Row("Force Quit", () => Glass.Windows.EndTask(owners)) { Danger = true }); }
                if (options.Count > 0) rows.Add(new GlassMenu.Row("Options", options));
            }
            if (rows.Count == 0) return;
            if (rows[rows.Count - 1] == GlassMenu.Row.Line) rows.RemoveAt(rows.Count - 1); // (a jump list with nothing under it)
            Rect r = IconRect(it);
            double dpi = layer.Dpi;
            double off = Theme.IPhone ? 22 : 10;
            if (it.Kind == DockKind.App && it.App != null) GlassMenu.NextApp = it.App.Parsing;
            if (Side == 0) GlassMenu.Show(rows, new Point(r.Left / dpi + r.Width / dpi / 2, r.Top / dpi - off), true);
            else GlassMenu.Show(rows, new Point(Side < 0 ? r.Right / dpi + off : r.Left / dpi - off, (r.Top + r.Height / 2) / dpi), false, false, Side < 0 ? 1 : -1);
            if (Theme.IPhone) Hold(it);
        }

        // "2 windows · 640 MB" (memory: every process of its programs, as Task Manager's group adds them up, roughly:
        // working sets, so shared pages count in each); "Not open"

        // "2 windows · 410 MB": how many windows, and the memory of every process of the same programs (a menu's header)
        // "N windows" at once; with the memory ("N windows · MB") from Usage, which scans processes: off the UI thread (Row.App)
        public static string Count(ICollection<AppWindow> windows) { return windows.Count == 0 ? "Not open" : windows.Count == 1 ? "1 window" : windows.Count + " windows"; }

        public static string Usage(ICollection<AppWindow> windows)
        {
            if (windows.Count == 0) return "Not open";
            string wins = Count(windows);
            long bytes = 0;
            foreach (string name in windows.Where(w => w.Exe != null && w.Pid > 0).Select(w => System.IO.Path.GetFileNameWithoutExtension(w.Exe)).Distinct(StringComparer.OrdinalIgnoreCase))
                foreach (var p in System.Diagnostics.Process.GetProcessesByName(name)) { try { bytes += p.WorkingSet64; } catch { } p.Dispose(); }
            return bytes > 0 ? wins + " · " + Downloads.Size(bytes) : wins;
        }

        // iPhone style: while an icon's menu is open it lifts and grows, the other icons dim
        DockItem held;
        void Hold(DockItem it)
        {
            held = it;
            foreach (DockItem i in items) if (!i.IsLine && i.Visual != null) i.Visual.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(i == it ? 1 : 0.35, TimeSpan.FromMilliseconds(200)));
            Action back = null;
            back = () =>
            {
                GlassMenu.MenuClosed -= back;
                if (held != it) return; // (another icon's menu took over)
                held = null;
                foreach (DockItem i in items)
                {
                    if (i.Visual == null) continue;
                    FrameworkElement v = i.Visual;
                    var a = new DoubleAnimation(1, TimeSpan.FromMilliseconds(260));
                    a.Completed += (s, e) => { if (held == null) { v.BeginAnimation(UIElement.OpacityProperty, null); v.Opacity = 1; } };
                    v.BeginAnimation(UIElement.OpacityProperty, a);
                }
                Kick();
            };
            GlassMenu.MenuClosed += back;
            Kick();
        }

        internal static string Short(string s) { return s.Length > 46 ? s.Substring(0, 45) + "…" : s; }

        // The item's jump list (JumpLists.cs), waiting at most waitMs; null if not read yet. Running: the window's own AppID
        // (Chrome profiles, apps that set one), else Start's
        static List<JumpItem> Jump(DockItem it, int waitMs)
        {
            if (it.Kind != DockKind.App) return null;
            string exe = it.Wins.Select(w => w.Exe).FirstOrDefault(e => e != null) ?? it.App.Exe;
            string id = JumpLists.AppId(it.Wins.Select(w => w.Aumid).FirstOrDefault(a => a != null) ?? it.App.Aumid, it.App.Id, exe);
            return id != null ? JumpLists.Get(id, exe, waitMs) : null;
        }

        // An item's icon on screen, in physical pixels
        public Rect IconRect(DockItem it)
        {
            return layer.ScreenRect(it);
        }

        public Rect IconRectFor(string exe, string aumid)
        {
            DockItem it = items.FirstOrDefault(i => i.Kind == DockKind.App && Owns(i.App, new AppWindow { Exe = exe, Aumid = aumid }));
            return it != null ? IconRect(it) : Rect.Empty;
        }


        public void Pin(AppEntry a)
        {
            List<string> pins = Pins();
            if (!pins.Contains(a.Id)) pins.Add(a.Id);
            Settings.Set("dock_pins", string.Join("|", pins));
            Refresh();
        }
        public double LayerCenterForShot() { return layer.Length / 2; }

        // --shot self-check, no window shown: at sizes 36/48/72 on each edge, the icons' slots don't overlap, an icon sits
        // inside the pill, the magnified icon (bouncing) and its label stay inside the window, the window fits the screen,
        // and enough icons fit; bottom at 48 must match the old fixed layout exactly
        public static string LayoutCheck2()
        {
            double keepIcon = IconSize; int keepSide = Side;
            var fails = new List<string>();
            int fewest = int.MaxValue;
            Rect screen = new Rect(0, 0, SystemParameters.PrimaryScreenWidth, SystemParameters.PrimaryScreenHeight), work = SystemParameters.WorkArea;
            try
            {
                foreach (int side in new[] { 0, -1, 1 })
                    foreach (double size in new[] { 36.0, 48, 72 })
                    {
                        Use(size, side);
                        string at = (side == 0 ? "bottom" : side < 0 ? "left" : "right") + " " + size + ": ";
                        double thick = IconLayer.Thick(side);
                        Rect win = IconLayer.Where(side, thick, screen, work);
                        double length = side == 0 ? win.Width : win.Height;
                        // 10 icons with a line after the 6th and the 8th, unmagnified, centred like Frame does
                        var widths = new List<double>();
                        for (int n = 0; n < 12; n++) widths.Add(n == 6 || n == 9 ? SepWidth : Slot);
                        double a = length / 2 - widths.Sum() / 2, inset = IconLayer.Inset;
                        Rect prev = Rect.Empty;
                        foreach (double w in widths)
                        {
                            double face = w == Slot ? IconSize : 1;
                            Rect r = IconLayer.Box(side, thick, a + w / 2 - face / 2, face, inset, IconSize + Foot);
                            if (!prev.IsEmpty && prev.IntersectsWith(r)) fails.Add(at + "slots overlap");
                            prev = r;
                            a += w;
                        }
                        if (inset < Gap || inset + IconSize + Foot > Gap + PillHeight) fails.Add(at + "icon outside the pill");
                        double far = inset + (IconSize + Foot) * MaxScale + 20 * Unit; // magnified and mid-bounce
                        if (far > thick) fails.Add(at + "magnified icon leaves the window");
                        if (side != 0 && Gap + PillHeight + 8 + LabelMax > thick) fails.Add(at + "label leaves the window");
                        Rect pill = IconLayer.Box(side, thick, 0, length, Gap, PillHeight);
                        if (pill.Left < 0 || pill.Top < 0 || pill.Right > win.Width + 0.01 || pill.Bottom > win.Height + 0.01) fails.Add(at + "pill outside the window");
                        Rect bounds = side == 0 ? screen : new Rect(screen.Left, work.Top, screen.Width, work.Height);
                        bounds.Inflate(0.01, 0.01);
                        if (!bounds.Contains(win)) fails.Add(at + "window off the screen " + win);
                        // icons that fit with the magnified bulge (about 0.55 x Radius of extra length)
                        int fit = (int)((length - 2 * Pad - 2 * SepWidth - (MaxScale - 1) * Radius) / Slot);
                        fewest = Math.Min(fewest, fit);
                        if (fit < 8) fails.Add(at + "only " + fit + " icons fit");
                        if (side == 0 && size == 48)
                        {
                            Rect icon = IconLayer.Box(0, thick, 0, IconSize, inset, IconSize + Foot);
                            if (thick != 152 || Slot != 58 || PillHeight != 66 || Math.Abs(icon.Top - 84) > 1e-9 || Math.Abs(pill.Top - 78) > 1e-9) fails.Add(at + "differs from the old bottom layout");
                        }
                    }
            }
            finally { Use(keepIcon, keepSide); }
            // minimize into a side dock (MinimizeFx): turned back it's the same rect, and the dock's edge counts as "down"
            foreach (int side in new[] { -1, 1 })
            {
                var r = new Rect(10, 20, 30, 40);
                Rect edge = new Rect(side < 0 ? 0 : 1900, 500, 10, 10), mid = new Rect(950, 500, 10, 10);
                if (MinimizeFx.Back(MinimizeFx.Turn(r, side), side) != r || MinimizeFx.Turn(edge, side).Bottom <= MinimizeFx.Turn(mid, side).Bottom)
                    fails.Add((side < 0 ? "left" : "right") + ": minimize flight turned wrong");
            }
            if (App.Dock != null && App.Dock.layer != null) { string placed = App.Dock.layer.PlacedCheck(); if (placed != null) fails.Add(placed); }
            return (fails.Count == 0 ? "PASS" : "FAIL " + string.Join("; ", fails.Take(6)) + " |") + " dock layout check: 3 edges x sizes 36/48/72, at least " + fewest + " icons fit, icons and dividers placed by transform";
        }
        internal const double LabelMax = 202; // a side dock's label: 180 of text + padding and rim
    }

    // ---------------------------------------------------------------- the dock window: Liquid Glass pill + icons

    public class IconLayer : Window
    {
        readonly Dock dock;
        readonly Canvas canvas = new Canvas();
        readonly Border label = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(10, 4, 10, 5), Opacity = 0, IsHitTestVisible = false };
        readonly TextBlock labelText = new TextBlock { FontFamily = Theme.Text, FontSize = 13, Foreground = Brushes.White, TextTrimming = TextTrimming.CharacterEllipsis }; // (its plate is dark in Light mode too)
        // Nearly invisible strip over the pill, so the mouse is tracked between icons too (alpha 1 isn't click-through)
        readonly Rectangle band = new Rectangle { Fill = new SolidColorBrush(Color.FromArgb(1, 0, 0, 0)) };
        readonly ScaleTransform bandSize = new ScaleTransform(0.001, 0.001);
        readonly TranslateTransform bandMove = new TranslateTransform();
        Rect bandRect = Rect.Empty;
        readonly Image backdrop = new Image { Stretch = Stretch.Fill };
        readonly LiquidEffect glass = new LiquidEffect();
        readonly TranslateTransform slide = new TranslateTransform();
        IntPtr handle;
        readonly int side = Dock.Side; // (fixed for this window: Dock.Reload makes a new one)
        readonly double thick;         // across the dock: pill, room to magnify, bounce and label, and the shadow gap
        bool V { get { return side != 0; } }
        const double LabelRoom = 170;  // a side dock's label sits beside the icon, inside this window

        public static double Thick(int side) { return Dock.PillHeight + Dock.Headroom + Dock.Gap + (side != 0 ? LabelRoom : 0); }

        // The window in DIPs: centred along its screen edge; a side dock along the work area (clear of the menu bar)
        public static Rect Where(int side, double thick, Rect screen, Rect work)
        {
            // (the whole edge: FitSize shrinks the icons to fit it; capped at 1100 the pill ran past the window's ends)
            if (side == 0) return new Rect(screen.Left, screen.Bottom - thick, screen.Width, thick);
            double h = work.Height;
            return new Rect(side < 0 ? screen.Left : screen.Right - thick, work.Top + (work.Height - h) / 2, thick, h);
        }

        // An icon's edge-side start, inward from the screen edge (its dot side; the icon itself is on the far side)
        public static double Inset { get { return Dock.Gap + (Dock.PillHeight - Dock.IconSize - Dock.Foot) / 2 - 2 * Dock.Unit; } }

        // along a..a+aw, inward u..u+uw -> a rect in the window (bottom: inward goes up from the window's bottom)
        public static Rect Box(int side, double thick, double a, double aw, double u, double uw)
        {
            if (side == 0) return new Rect(a, thick - u - uw, aw, uw);
            return new Rect(side < 0 ? u : thick - u - uw, a, uw, aw);
        }
        Rect Box(double a, double aw, double u, double uw) { return Box(side, thick, a, aw, u, uw); }

        // The window's length along the dock
        public double Length { get { return V ? ActualHeight : ActualWidth; } }

        void Fit()
        {
            Rect r = Where(side, thick, new Rect(0, 0, SystemParameters.PrimaryScreenWidth, SystemParameters.PrimaryScreenHeight), SystemParameters.WorkArea);
            Left = r.Left; Top = r.Top; Width = r.Width; Height = r.Height;
        }

        public IconLayer(Dock dock)
        {
            this.dock = dock;
            thick = Thick(side);
            if (V) labelText.MaxWidth = Dock.LabelMax - 22;
            WindowStyle = WindowStyle.None;
            // Drawn see-through by the GPU (SeeThrough): as a WPF see-through window each magnification frame of this
            // screen-wide strip was read back and copied by the CPU, the dock's stutter. Trimmed to its icons for clicks (Place).
            AllowsTransparency = false;
            Background = Brushes.Transparent;
            ShowInTaskbar = false;
            Topmost = true;
            ResizeMode = ResizeMode.NoResize;
            ShowActivated = false;
            UseLayoutRounding = true;
            TextOptions.SetTextRenderingMode(this, TextRenderingMode.Grayscale);
            Fit(); // (the gap between the pill and the screen edge holds its shadow)
            label.Background = new SolidColorBrush(Color.FromArgb(200, 36, 34, 40));
            label.BorderBrush = new SolidColorBrush(Color.FromArgb(60, 255, 255, 255));
            label.BorderThickness = new Thickness(1);
            label.Child = labelText;
            band.Width = band.Height = 1;
            var bandT = new TransformGroup(); bandT.Children.Add(bandSize); bandT.Children.Add(bandMove);
            band.RenderTransform = bandT;
            canvas.Children.Add(band);
            canvas.Children.Add(label);
            RenderOptions.SetBitmapScalingMode(backdrop, BitmapScalingMode.Linear);
            backdrop.Effect = glass;
            var root = new Grid();
            root.Children.Add(backdrop);
            root.Children.Add(canvas);
            root.RenderTransform = slide;
            Content = root;
            Loaded += (s, e) => { ApplyTint(); ApplyColour(false); Refresh(); };
            // Resolution / Win+P changes: back to the centre of its edge of the (new) screen
            EventHandler moved = (s, e) => Dispatcher.BeginInvoke(new Action(() =>
            {
                Fit();
                if (IsVisible) Refresh(); // (a game changing resolution: nothing to redo behind it)
            }));
            Microsoft.Win32.SystemEvents.DisplaySettingsChanged += moved;
            Closed += (s, e) => Microsoft.Win32.SystemEvents.DisplaySettingsChanged -= moved; // (Reload closes this window: the static event kept it alive)
            MouseMove += (s, e) => dock.MouseAt(Along(e.GetPosition(canvas)));
            MouseLeave += (s, e) => dock.MouseGone();
        }

        public double Along(Point p) { return V ? p.Y : p.X; }

        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            handle = new WindowInteropHelper(this).Handle;
            Native.ToolStyle(handle, true, false);
            Native.NoTransitions(handle);
            SeeThrough.Compose(handle);
            // Files dragged from Explorer: Windows blocks drag-and-drop into admin windows, but lets the older file drop
            // through once these three messages are allowed
            Native.RevokeDragDrop(handle);
            Native.DragAcceptFiles(handle, true);
            // Windows' shell notices (the taskbar gets these): HSHELL_FLASH = an app wants attention
            int shellMsg = Native.RegisterWindowMessage("SHELLHOOK");
            Native.ChangeWindowMessageFilterEx(handle, shellMsg, 1, IntPtr.Zero);
            Native.RegisterShellHookWindow(handle);
            foreach (int m in new[] { 0x233, 0x49, 0x4A }) Native.ChangeWindowMessageFilterEx(handle, m, 1, IntPtr.Zero); // WM_DROPFILES, WM_COPYGLOBALDATA, WM_COPYDATA
            HwndSource.FromHwnd(handle).AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool done) =>
            {
                if (msg == shellMsg) { if (w.ToInt64() == 0x8006) dock.Attention(l); return IntPtr.Zero; } // HSHELL_FLASH
                if (msg != 0x233) return IntPtr.Zero;
                done = true;
                var files = new List<string>();
                POINT at;
                Native.DragQueryPoint(w, out at); // client pixels
                int n = Native.DragQueryFile(w, -1, null, 0);
                for (int i = 0; i < n; i++)
                {
                    // sized to the path: a fixed buffer cut long paths, and a cut path can name its parent folder (dropped on Trash)
                    var sb = new System.Text.StringBuilder(Native.DragQueryFile(w, i, null, 0) + 1);
                    Native.DragQueryFile(w, i, sb, sb.Capacity);
                    files.Add(sb.ToString());
                }
                Native.DragFinish(w);
                try { dock.DropFiles((V ? at.Y : at.X) / Dpi, files); } catch (Exception ex) { Log.Write("dock drop: " + ex.GetType().Name); } // (messages can hold the files' paths)
                return IntPtr.Zero;
            });
        }

        // The Glass slider: the dock's own glass (designed with a 0.05 milk) follows it
        // Settings > General "Glass colour": the Dock's glass (Default in the per-app and per-menu modes)
        public void ApplyColour(bool glide) { GlassColours.Wash(glass, LiquidEffect.TintProperty, GlassColours.For("dock", null), glide); }

        public void ApplyTint()
        {
            var l = (System.Windows.Media.Media3D.Point4D)glass.GetValue(LiquidEffect.LightProperty);
            l.W = GlassWindow.Mix(0.05);
            glass.SetValue(LiquidEffect.LightProperty, l);
            GlassWindow.Frost(glass);
        }

        // A screen pixel's place along the dock in this window's own units (where the icons are laid out)
        public double CanvasAlong(POINT p)
        {
            RECT r;
            Native.GetWindowRect(handle, out r);
            return (V ? p.Y - r.Top : p.X - r.Left) / Dpi;
        }

        static readonly Brush Badge = Gradient(Color.FromRgb(255, 69, 58), Color.FromRgb(225, 40, 32));
        static readonly Brush BadgeRim = new SolidColorBrush(Color.FromArgb(120, 255, 255, 255));

        ImageSource IconFor(DockItem it)
        {
            switch (it.Kind)
            {
                case DockKind.Apps: return AppsIcon();
                case DockKind.Control: return ControlIcon();
                case DockKind.Trash: return TrashIcon(dock.TrashFull); // (the last count CheckTrash read off the UI thread: the query wakes every drive)
                case DockKind.Mission: return MissionIcon();
                case DockKind.Games: return GamesIcon();
                case DockKind.Downloads: return Icons.Get(Stack.Folder, 256);
                default: return it.App.Icon ?? Icons.Get(it.App.Parsing, 256) ?? (it.App.Exe != null ? Icons.Get(it.App.Exe, 256) : null);
            }
        }

        // Mission Control: three small windows on a dark tile
        static ImageSource missionIcon;
        static ImageSource MissionIcon()
        {
            if (missionIcon != null) return missionIcon;
            missionIcon = Tile(Color.FromRgb(70, 96, 150), Color.FromRgb(36, 46, 78), dc =>
            {
                var white = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255));
                var dim = new SolidColorBrush(Color.FromArgb(150, 255, 255, 255));
                dc.DrawRoundedRectangle(dim, null, new Rect(46, 60, 72, 54), 9, 9);
                dc.DrawRoundedRectangle(dim, null, new Rect(138, 60, 72, 54), 9, 9);
                dc.DrawRoundedRectangle(white, null, new Rect(70, 132, 116, 72), 11, 11);
            });
            return missionIcon;
        }

        // Games: Windows' controller glyph on a purple tile
        static ImageSource gamesIcon;
        static ImageSource GamesIcon()
        {
            if (gamesIcon != null) return gamesIcon;
            gamesIcon = Tile(Color.FromRgb(150, 82, 220), Color.FromRgb(72, 36, 140), dc =>
            {
                var text = new FormattedText("", System.Globalization.CultureInfo.InvariantCulture, FlowDirection.LeftToRight,
                    new Typeface("Segoe Fluent Icons, Segoe MDL2 Assets"), 140, new SolidColorBrush(Color.FromArgb(240, 255, 255, 255)), 1.0);
                dc.DrawText(text, new Point(128 - text.Width / 2, 128 - text.Height / 2));
            });
            return gamesIcon;
        }

        static ImageSource Tile(Color top, Color bottom, Action<DrawingContext> draw)
        {
            var dv = new DrawingVisual();
            using (DrawingContext dc = dv.RenderOpen())
            {
                dc.DrawRoundedRectangle(new LinearGradientBrush(top, bottom, 90), null, new Rect(4, 4, 248, 248), 56, 56);
                draw(dc);
            }
            var bmp = new RenderTargetBitmap(256, 256, 96, 96, PixelFormats.Pbgra32);
            bmp.Render(dv);
            bmp.Freeze();
            return bmp;
        }

        public double Dpi { get { var s = PresentationSource.FromVisual(this); return s != null ? s.CompositionTarget.TransformToDevice.M11 : App.SystemDpi; } }

        public void RaiseTop() { Native.SetWindowPos(handle, Native.HWND_TOPMOST, 0, 0, 0, 0, Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE); }

        // The glass pill, w long, centred along the window's screen edge
        public void Pill(double w)
        {
            glass.Place(ActualWidth, ActualHeight, Box((Length - w) / 2, w, Dock.Gap, Dock.PillHeight), 22 * Dock.Unit, true);
        }

        public void Refresh()
        {
            RECT r;
            if (handle == IntPtr.Zero || !Native.GetWindowRect(handle, out r)) return;
            var rect = new Int32Rect(r.Left, r.Top, r.Width, r.Height);
            if (!IsVisible) { var bs = Backdrop.Capture(handle, rect, false, 5); if (bs != null) backdrop.Source = bs; return; }
            Backdrop.CaptureLater(handle, rect, 5, Dispatcher, bs => { if (bs != null) backdrop.Source = bs; }); // (not on the UI thread: the slide hitched)
        }

        // The dock's spot on screen in physical pixels: the strip along this window's screen edge holding the pill
        public RECT Spot()
        {
            RECT r;
            Native.GetWindowRect(handle, out r);
            int depth = (int)Math.Round((Dock.PillHeight + Dock.Gap + 6) * Dpi);
            if (side == 0) r.Top = r.Bottom - depth;
            else if (side < 0) r.Right = r.Left + depth;
            else r.Left = r.Right - depth;
            // along the edge: the pill and a little beside it (the window spans the whole edge; the rest of it isn't the dock)
            double from = V ? bandRect.Top : bandRect.Left, length = V ? bandRect.Height : bandRect.Width, dpi = Dpi;
            if (bandRect.IsEmpty || length <= 0) return r;
            int a = (int)Math.Round((from - 12) * dpi), b = (int)Math.Round((from + length + 12) * dpi);
            if (V) { r.Bottom = Math.Min(r.Bottom, r.Top + b); r.Top = Math.Max(r.Top, r.Top + a); }
            else { r.Right = Math.Min(r.Right, r.Left + b); r.Left = Math.Max(r.Left, r.Left + a); }
            return r;
        }

        DependencyProperty SlideAxis { get { return V ? TranslateTransform.XProperty : TranslateTransform.YProperty; } }
        double Slid { get { return Math.Abs((double)slide.GetValue(SlideAxis)); } }

        // Slides out over its screen edge, then hides (so nothing of it can catch a click); fullscreen = at once
        public void SlideOut(bool now)
        {
            HideLabel();
            var anim = new DoubleAnimation(side < 0 ? -thick : thick, TimeSpan.FromMilliseconds(now ? 1 : 220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
            anim.Completed += (s, e) => { if (Slid > 1) Visibility = Visibility.Hidden; };
            slide.BeginAnimation(SlideAxis, anim);
        }

        public void SlideIn()
        {
            Visibility = Visibility.Visible;
            RaiseTop();
            var anim = new DoubleAnimation(0, TimeSpan.FromMilliseconds(380)) { EasingFunction = new Spring() };
            anim.Completed += (s, e) => { if (IsVisible && Slid == 0) Refresh(); };
            slide.BeginAnimation(SlideAxis, anim);
        }

        // Settings > General "Icon Colours" > Dock Downloads: a ring fills over the Downloads stack while something downloads
        // (the average of those that say how far they are). Listens only while the icon is in the dock
        void DownloadRing(Grid g, double k)
        {
            double size = Dock.IconSize * 0.58, t = 3.2 * k;
            var holder = new Grid { Width = Dock.IconSize, Height = Dock.IconSize, IsHitTestVisible = false, Visibility = Visibility.Collapsed };
            holder.Children.Add(new Ellipse { Width = size, Height = size, StrokeThickness = t, Stroke = new SolidColorBrush(Color.FromArgb(110, 0, 0, 0)) });
            var bar = new Ellipse { Width = size, Height = size, StrokeThickness = t, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(-90) };
            holder.Children.Add(bar);
            Far(holder, 0);
            g.Children.Add(holder);
            Action show = () =>
            {
                var live = Downloads.List.Where(d => !d.Finished && d.Frac >= 0).ToList();
                bool on = live.Count > 0 && IconColors.On("dock_download");
                holder.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
                if (!on) return;
                bar.Stroke = IconColors.Brush(IconColors.Blue);
                double turn = Math.PI * (size - t) / t; // (dashes count in stroke widths)
                bar.StrokeDashArray = new DoubleCollection { Math.Max(0.01, turn * Math.Min(1, live.Average(d => d.Frac))), turn * 2 };
            };
            g.Loaded += (s, e) => { Downloads.Changed -= show; IconColors.Changed -= show; Downloads.Changed += show; IconColors.Changed += show; show(); };
            g.Unloaded += (s, e) => { Downloads.Changed -= show; IconColors.Changed -= show; };
        }

        // A blue bar along the bottom of a browser's icon while it downloads (Firefox: its .part files; Chromium browsers:
        // .crdownload, which doesn't say which browser, so every open one shows it). Same switch as the Downloads ring
        internal static readonly string[] Browsers = { "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "chromium", "thorium" };
        void DownloadBar(DockItem it, Grid g, double k)
        {
            string exe = it.App == null || it.App.Exe == null ? null : System.IO.Path.GetFileNameWithoutExtension(it.App.Exe).ToLowerInvariant();
            if (exe == null || !Browsers.Contains(exe)) return;
            bool firefox = exe == "firefox";
            double w = Dock.IconSize * 0.62, h = 4 * k;
            var grow = new ScaleTransform(0, 1);
            var fill = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(h / 2), HorizontalAlignment = HorizontalAlignment.Left, RenderTransformOrigin = new Point(0, 0.5), RenderTransform = grow };
            var track = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(h / 2), Background = new SolidColorBrush(Color.FromArgb(120, 0, 0, 0)), Child = fill, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 7 * k) };
            var holder = new Grid { Width = Dock.IconSize, Height = Dock.IconSize, IsHitTestVisible = false, Visibility = Visibility.Collapsed };
            holder.Children.Add(track);
            Far(holder, 0);
            g.Children.Add(holder);
            Action show = () =>
            {
                var live = Downloads.List.Where(d => !d.Finished && d.Frac >= 0 && d.Source == (firefox ? "Firefox" : "Browser")).ToList();
                bool on = live.Count > 0 && it.Wins.Count > 0 && IconColors.On("dock_download");
                holder.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
                if (!on) { grow.BeginAnimation(ScaleTransform.ScaleXProperty, null); grow.ScaleX = 0; return; }
                fill.Background = IconColors.Brush(IconColors.Blue);
                grow.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(Math.Min(1, live.Average(d => d.Frac)), TimeSpan.FromMilliseconds(450)) { EasingFunction = Motion.Standard });
            };
            g.Loaded += (s, e) => { Downloads.Changed -= show; IconColors.Changed -= show; Downloads.Changed += show; IconColors.Changed += show; show(); };
            g.Unloaded += (s, e) => { Downloads.Changed -= show; IconColors.Changed -= show; };
        }

        public void Build(DockItem it)
        {
            // The icon on the far side of its cell, the running dot on the screen-edge side
            double k = Dock.Unit, across = Dock.IconSize + Dock.Foot;
            var g = new Grid { Width = V ? across : Dock.IconSize, Height = V ? Dock.IconSize : across, Background = Brushes.Transparent };
            if (it.IsLine)
            {
                if (V) g.Height = 1; else g.Width = 1;
                var soft = new LinearGradientBrush { StartPoint = V ? new Point(0, 0.5) : new Point(0.5, 0), EndPoint = V ? new Point(1, 0.5) : new Point(0.5, 1) };
                soft.GradientStops.Add(new GradientStop(Color.FromArgb(0, 255, 255, 255), 0));
                soft.GradientStops.Add(new GradientStop(Color.FromArgb(80, 255, 255, 255), 0.3));
                soft.GradientStops.Add(new GradientStop(Color.FromArgb(80, 255, 255, 255), 0.7));
                soft.GradientStops.Add(new GradientStop(Color.FromArgb(0, 255, 255, 255), 1));
                soft.Freeze();
                var line = new Rectangle { Fill = soft };
                if (V) { line.Height = 1; line.Width = Dock.IconSize - Dock.Foot; } else { line.Width = 1; line.Height = Dock.IconSize - Dock.Foot; }
                Far(line, 5 * k);
                g.Children.Add(line);
                Placed(g); // (Place moves every item by this transform: without it a divider sat at the corner)
                it.Visual = g;
                return;
            }
            var img = new Image { Width = Dock.IconSize, Height = Dock.IconSize };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
            img.Source = IconFor(it);
            var dot = new Ellipse { Width = 4 * k, Height = 4 * k, Fill = Theme.Primary, Opacity = 0 };
            if (side == 0) dot.VerticalAlignment = VerticalAlignment.Bottom; else dot.HorizontalAlignment = side < 0 ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            FrameworkElement face = Squircle(img);
            Far(face, 0);
            g.Children.Add(face);
            g.Children.Add(dot);
            if (it.Kind == DockKind.App)
            {
                // the icon's top right corner (on a right dock the cell's right side is the dot's)
                it.BadgeCount = new TextBlock { FontFamily = Theme.Text, FontSize = 10.5 * k, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, -1 * k, 0, 0) };
                it.Badge = new Border { MinWidth = 17 * k, Height = 17 * k, CornerRadius = new CornerRadius(8.5 * k), Padding = new Thickness(4 * k, 0, 4 * k, 0), Background = Badge, BorderBrush = BadgeRim, BorderThickness = new Thickness(1), Child = it.BadgeCount, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, -5 * k, side > 0 ? Dock.Foot - 5 * k : -5 * k, 0), Opacity = 0, IsHitTestVisible = false, RenderTransformOrigin = new Point(0.5, 0.5) };
                g.Children.Add(it.Badge);
                DownloadBar(it, g, k);
            }
            if (it.Kind == DockKind.Downloads) DownloadRing(g, k);
            Placed(g);
            g.MouseEnter += (s, e) => { if (!dock.Hover(it)) ShowLabel(it); };
            g.MouseLeftButtonUp += (s, e) => { g.ReleaseMouseCapture(); dock.Click(it); e.Handled = true; };
            g.MouseRightButtonUp += (s, e) => { HideLabel(); dock.Menu(it); e.Handled = true; };
            // Captured so a drag keeps following the mouse (and the drop arrives) even off the icon
            g.MouseLeftButtonDown += (s, e) => { img.Opacity = 0.7; dock.Press(it, Along(e.GetPosition(canvas))); g.CaptureMouse(); };
            g.MouseLeave += (s, e) => { img.Opacity = 1; dock.Unhover(it); };
            g.LostMouseCapture += (s, e) => { img.Opacity = 1; g.Dispatcher.BeginInvoke(new Action(() => dock.Released(it)), DispatcherPriority.Input); };
            g.PreviewMouseLeftButtonUp += (s, e) => { img.Opacity = 1; };
            it.Visual = g;
            it.Icon = img;
            it.Dot = dot;
        }

        // e on its cell's far side (away from the screen edge), m in from it
        void Far(FrameworkElement e, double m)
        {
            if (side == 0) { e.VerticalAlignment = VerticalAlignment.Top; e.Margin = new Thickness(0, m, 0, 0); return; }
            e.VerticalAlignment = VerticalAlignment.Center;
            e.HorizontalAlignment = side < 0 ? HorizontalAlignment.Right : HorizontalAlignment.Left;
            e.Margin = side < 0 ? new Thickness(0, 0, m, 0) : new Thickness(m, 0, 0, 0);
        }

        // Scaled from the screen edge, then moved to its spot (Place)
        void Placed(FrameworkElement g)
        {
            g.RenderTransformOrigin = side == 0 ? new Point(0.5, 1) : new Point(side < 0 ? 0 : 1, 0.5); // grows from the screen edge
            var place = new TransformGroup();
            place.Children.Add(new ScaleTransform(1, 1));
            place.Children.Add(new TranslateTransform());
            g.RenderTransform = place;
        }
        // Every item can be placed (Dock.LayoutCheck2): an icon and a divider, built here
        internal string PlacedCheck()
        {
            var fails = new List<string>();
            foreach (bool line in new[] { false, true })
            {
                var it = new DockItem { Kind = line ? DockKind.Separator : DockKind.Trash };
                Build(it);
                var tg = it.Visual == null ? null : it.Visual.RenderTransform as TransformGroup;
                if (tg == null || tg.Children.Count != 2 || !(tg.Children[0] is ScaleTransform) || !(tg.Children[1] is TranslateTransform)) fails.Add(line ? "a divider" : "an icon");
            }
            return fails.Count == 0 ? null : string.Join(", ", fails) + " has no placing transform";
        }

        public void Sync(List<DockItem> items)
        {
            var keep = new HashSet<UIElement>(items.Select(i => (UIElement)i.Visual)) { label, band };
            for (int n = canvas.Children.Count - 1; n >= 0; n--) if (!keep.Contains(canvas.Children[n])) canvas.Children.RemoveAt(n);
            foreach (DockItem i in items)
                if (!canvas.Children.Contains(i.Visual))
                {
                    canvas.Children.Insert(1, i.Visual); // above the band, below the label
                    i.Visual.Opacity = 0;
                    i.Visual.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(260)));
                }
        }

        List<DockItem> placed;
        void Replace() { if (placed != null) Place(placed); } // (the label came or went: the clickable part follows it)

        public void Place(List<DockItem> items)
        {
            placed = items;
            double inset = Inset, across = Dock.IconSize + Dock.Foot;
            foreach (DockItem it in items)
            {
                FrameworkElement v = it.Visual;
                double w = it.IsLine ? 1 : Dock.IconSize;
                Rect r = Box(it.X - w / 2, w, inset + it.Lift, across);
                // placed by a transform (no Canvas.Left / Top: those ran a layout pass on every magnification frame)
                var tg = v.RenderTransform as TransformGroup;
                if (tg != null) { var st = (ScaleTransform)tg.Children[0]; st.ScaleX = st.ScaleY = it.Scale; var tt = (TranslateTransform)tg.Children[1]; tt.X = r.Left; tt.Y = r.Top; }
            }
            if (label.Tag is DockItem) PlaceLabel((DockItem)label.Tag);
            if (items.Count > 0)
            {
                DockItem a = items[0], b = items[items.Count - 1];
                double start = a.X - Dock.Slot * a.Scale / 2 - Dock.Pad, end = b.X + Dock.Slot * b.Scale / 2 + Dock.Pad;
                Rect r = Box(start, Math.Max(0, end - start), Dock.Gap, Dock.PillHeight);
                // (a 1x1 rectangle scaled and moved: a transform each frame, no layout pass)
                bandRect = r;
                bandSize.ScaleX = Math.Max(0.001, r.Width); bandSize.ScaleY = Math.Max(0.001, r.Height);
                bandMove.X = r.Left; bandMove.Y = r.Top;
                // Clickable (and drawn): the pill with its shadow, every icon as far as it reaches (magnified, bouncing,
                // dragged) and the name label; the rest of the strip lets clicks through to the windows behind
                Rect hit = Rect.Inflate(r, 26, 26); // (26: the glass shadow, LiquidEffect)
                foreach (DockItem it in items)
                {
                    double w = (it.IsLine ? 1 : Dock.IconSize) * it.Scale;
                    Rect cell = Box(it.X - w / 2, w, inset + it.Lift, across * it.Scale);
                    cell.Inflate(4 * Dock.Unit * it.Scale, 4 * Dock.Unit * it.Scale); // (the red badge sits a little past the cell)
                    hit.Union(cell);
                }
                if (label.Tag is DockItem || label.Opacity > 0) hit.Union(new Rect(Canvas.GetLeft(label), Canvas.GetTop(label), label.DesiredSize.Width, label.DesiredSize.Height));
                hit.Intersect(new Rect(0, 0, ActualWidth, ActualHeight));
                SeeThrough.Clip(handle, hit, Dpi, ref clipped);
            }
        }
        Int32Rect clipped;

        void ShowLabel(DockItem it)
        {
            if (it.IsLine) return;
            labelText.Text = it.Bubble;
            label.Tag = it;
            label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            PlaceLabel(it);
            GlassWindow.Fade(label, 1, 120);
            Replace();
        }

        // Past the (magnified, lifted) icon, toward the screen's centre: above it, or beside it on a side dock
        void PlaceLabel(DockItem it)
        {
            Size s = label.DesiredSize;
            double aw = V ? s.Height : s.Width, uw = V ? s.Width : s.Height;
            double u = Dock.Gap + Dock.PillHeight + 8 + Dock.IconSize * (it.Scale - 1) + it.Lift;
            Rect r = Box(it.X - aw / 2, aw, Math.Min(u, thick - uw), uw); // (kept inside the window)
            Canvas.SetLeft(label, r.Left);
            Canvas.SetTop(label, r.Top);
        }

        public void HideLabel()
        {
            label.Tag = null;
            var a = new DoubleAnimation(0, TimeSpan.FromMilliseconds(120)) { EasingFunction = new QuadraticEase() };
            a.Completed += (s, e) => Replace();
            label.BeginAnimation(OpacityProperty, a);
        }

        public Rect ScreenRect(DockItem it)
        {
            if (it.Visual == null || !it.Visual.IsVisible) return Rect.Empty;
            Point p = it.Visual.PointToScreen(new Point(side < 0 ? Dock.Foot : 0, 0)); // the icon's corner in its cell (see Far)
            double dpi = Dpi;
            return new Rect(p.X, p.Y, Dock.IconSize * it.Scale * dpi, Dock.IconSize * it.Scale * dpi);
        }

        // ---------------------------------------------------------- generated icons (no Apple artwork)

        // macOS 26 look: every dock icon is a squircle. Icons that already fill a square are clipped to one;
        // other shapes (Chrome's circle, folders) sit centred on a solid dark squircle, so every icon has the same outline.
        static readonly Brush TileFill = Gradient(Color.FromRgb(74, 76, 86), Color.FromRgb(42, 44, 52));
        static readonly Brush TileRim = Gradient(Color.FromArgb(110, 255, 255, 255), Color.FromArgb(20, 255, 255, 255));

        static Brush Gradient(Color top, Color bottom)
        {
            var b = new LinearGradientBrush(top, bottom, 90);
            b.Freeze();
            return b;
        }

        static FrameworkElement Squircle(Image img)
        {
            double s = Dock.IconSize, r = 11 * Dock.Unit;
            var src = img.Source as BitmapSource;
            if (src != null && FillsSquare(src)) { img.Clip = new RectangleGeometry(new Rect(0, 0, s, s), r, r); return img; }
            img.Width = img.Height = s * 0.8;
            img.VerticalAlignment = VerticalAlignment.Center;
            img.HorizontalAlignment = HorizontalAlignment.Center;
            return new Border
            {
                Width = s, Height = s, CornerRadius = new CornerRadius(r), VerticalAlignment = VerticalAlignment.Top,
                Background = TileFill, BorderBrush = TileRim, BorderThickness = new Thickness(1), Child = img
            };
        }

        // Opaque near 3+ of the 4 corners = the artwork is already a square/squircle
        static bool FillsSquare(BitmapSource b)
        {
            if (b.Format != PixelFormats.Pbgra32 && b.Format != PixelFormats.Bgra32) b = new FormatConvertedBitmap(b, PixelFormats.Pbgra32, null, 0);
            int hits = 0;
            var px = new byte[4];
            // 20% in from each corner: rounder squircles (WhatsApp, Slack) count as full icons too
            foreach (double fx in new[] { 0.2, 0.8 })
                foreach (double fy in new[] { 0.2, 0.8 })
                {
                    b.CopyPixels(new Int32Rect((int)(b.PixelWidth * fx), (int)(b.PixelHeight * fy), 1, 1), px, 4, 0);
                    if (px[3] > 200) hits++;
                }
            return hits >= 3;
        }

        static ImageSource appsIcon;
        public static ImageSource AppsIcon()
        {
            if (appsIcon != null) return appsIcon;
            return appsIcon = Tile(Color.FromRgb(96, 112, 140), Color.FromRgb(52, 58, 76), dc =>
            {
                var tile = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255));
                for (int r = 0; r < 3; r++)
                    for (int c = 0; c < 3; c++)
                        dc.DrawRoundedRectangle(tile, null, new Rect(52 + c * 56, 52 + r * 56, 40, 40), 11, 11);
            });
        }

        // Control Center: two white switches on a dark tile
        static ImageSource controlIcon;
        public static ImageSource ControlIcon()
        {
            if (controlIcon != null) return controlIcon;
            return controlIcon = Tile(Color.FromRgb(84, 90, 108), Color.FromRgb(40, 43, 56), dc =>
            {
                var white = new SolidColorBrush(Color.FromArgb(240, 255, 255, 255));
                var pen = new Pen(white, 12);
                for (int i = 0; i < 2; i++)
                {
                    double y = 76 + i * 76;
                    dc.DrawRoundedRectangle(null, pen, new Rect(52, y, 152, 52), 26, 26);
                    dc.DrawEllipse(white, null, new Point(i == 0 ? 178 : 78, y + 26), 18, 18);
                }
            });
        }

        // Windows' own Recycle Bin picture, read fresh when it turns full or empty (the icon cache would keep the first one)
        static readonly ImageSource[] trash = new ImageSource[2];
        public ImageSource TrashIcon(bool full)
        {
            int i = full ? 1 : 0;
            if (trash[i] == null) trash[i] = Icons.Load("::{645FF040-5081-101B-9F08-00AA002F954E}", 256);
            return trash[i];
        }
    }

    // ---------------------------------------------------------------- glass right-click menu

    public static class GlassMenu
    {
        public class Row
        {
            public string Text; public Action Run;
            public List<Row> Sub;        // a submenu: "›" on the right, opens beside the row on hover (macOS) or click
            public ImageSource Icon;     // optional, 16 units, left of the text
            public string Detail;        // a header's grey line under the name
            public Func<string> DetailLater; // (read on the ThreadPool, then replaces Detail)
            public bool Head, Caption, Danger; // Head: big icon, name and Detail (not a button); Caption: a small grey section title; Danger: red
            internal bool Chip;          // (set when shown in a Buttons row)
            public List<Row> Chips;      // buttons side by side in one row (with icons: tiles, the icon over the text)
            public List<IntPtr> Wins; public Action<IntPtr> Pick; // live pictures of these windows (DWM thumbnails); a click picks one
            public Row(string text, Action run) { Text = text; Run = run; }
            public static Row Header(ImageSource icon, string name, string detail) { return new Row(name, (Action)null) { Icon = icon, Detail = detail, Head = true }; }
            public static Row App(ImageSource icon, string name, ICollection<AppWindow> wins) // (its memory fills in when read)
            {
                var copy = wins.ToList();
                return new Row(name, (Action)null) { Icon = icon, Detail = Dock.Count(copy), Head = true, DetailLater = copy.Count > 0 ? () => Dock.Usage(copy) : (Func<string>)null };
            }
            public static Row Title(string text) { return new Row(text, (Action)null) { Caption = true }; }
            public static Row Pictures(IEnumerable<IntPtr> wins, Action<IntPtr> pick) { return new Row("", (Action)null) { Wins = wins.Take(6).ToList(), Pick = pick }; }
            public static Row Buttons(IEnumerable<Row> chips) { return new Row("", (Action)null) { Chips = chips.Where(c => c != null).ToList() }; }
            public Row(string text, List<Row> sub) { Text = text; Sub = sub; }
            public static readonly Row Line = new Row(null, (Action)null);
        }

        static MenuWindow current;
        internal static void PerfPress(Key k) { if (current != null) current.Press(k); } // (CcPerf's menu run)
        public static string Check() { return MenuWindow.Check(); } // (self-check: submenu pages, breadcrumb, filter, keys)
        internal static Tuple<FrameworkElement, double> Sample() { return MenuWindow.Sample(); } // (MenuCheck: a typical app menu, laid out off screen)
        public static string NextApp; // the app the next menu belongs to (the Dock sets it): its glass takes the app's colour
        public static bool IsOpen { get { return current != null; } }

        // The desktop menu's mouse hook: a click outside the open menu (and its submenu) closes it, whether or not the
        // menu got the focus to see it go (Windows may not let Glass take the front after a click it kept from Explorer)
        public static void CloseUnless(POINT p) { if (current != null && !current.Holds(p)) current.FoldAway(); }
        public static event Action MenuClosed;

        // anchor is in WPF units; above = open upwards from the anchor; left = the menu starts at anchor.X
        // (otherwise it's centred on it); beside 1 / -1 = right / left of anchor.X, centred on anchor.Y (a side dock)
        public static void Show(List<Row> rows, Point anchor, bool above, bool left = false, int beside = 0)
        {
            rows = rows.Where((r, i) => r != Row.Line || (i > 0 && rows[i - 1] != Row.Line)).ToList(); // (no doubled separators)
            while (rows.Count > 0 && rows[rows.Count - 1] == Row.Line) rows.RemoveAt(rows.Count - 1);
            if (current != null) current.Finish();
            // One window kept for every menu (parked off screen between them): making a new window froze the screen ~61 ms
            // on each opening. Only if it's somehow still busy does a menu get a window of its own
            MenuWindow w = kept != null && kept.parked ? kept : null;
            if (w == null && kept == null) w = kept = new MenuWindow { Kept = true };
            if (w == null) w = new MenuWindow();
            w.Beside = beside; w.ColourApp = NextApp; // (Glass colour "Match each app")
            NextApp = null;
            w.Load(rows, anchor, above, left);
            current = w;
            w.Ended += () => { if (current == w) current = null; if (MenuClosed != null) MenuClosed(); };
            if (!w.IsVisible) { w.Show(); w.Activate(); }
            else w.Reopen();
        }
        static MenuWindow kept;

        // The kept window, made and drawn off screen a few seconds after Glass starts (not during a game), so the first
        // menu opens as fast as the rest
        public static void Arm()
        {
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(9) };
            t.Tick += (s, e) =>
            {
                t.Stop();
                if (kept != null || Glass.Focus.GameHold() != null) return;
                kept = new MenuWindow { Kept = true, ShowActivated = false };
                kept.Load(new List<Row> { new Row(" ", () => { }) }, new Point(-30000, 0), false, true);
                kept.parked = true; kept.closing = true;
                kept.Show();
            };
            t.Start();
        }

        // A menu. Round 5 (owner approved): a submenu slides in over its parent inside the same window (a back chevron and
        // a breadcrumb on top) instead of opening a second window beside it. The window is as wide as its widest page and
        // as tall as its tallest; the glass glides between page heights (its shape and clip move each frame, nothing is laid
        // out again: FLIP). Resting on a submenu row for 150 ms (hover intent: the pointer stopped) or clicking it slides it
        // in; the chevron, Left or Esc goes back. Typing in a submenu filters it; in the main menu a letter jumps to a row.
        class MenuWindow : GlassWindow
        {
            internal bool closing;
            readonly DispatcherTimer rest = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) }; // hover intent
            Border rested;              // the submenu row the pointer rests on
            internal int Beside;        // see Show (read when it's loaded)
            bool fromBottom;            // opened upwards (the Dock): the glass's bottom edge stays on the anchor
            internal bool Kept;         // the window every menu reuses (Show): parked when a menu ends, not closed
            internal bool parked;       // off screen, between menus
            Point anchor; bool leftAligned; Page main; int loadRun;
            readonly Grid pages = new Grid();
            readonly RectangleGeometry clip = new RectangleGeometry();
            readonly List<Page> open = new List<Page>(); // the main page first, the submenu showing last
            readonly Dictionary<Row, Page> subs = new Dictionary<Row, Page>();
            double W, H;                // the widest and the tallest page
            double shown; int shapeRun, slideRun;
            const double MaxWidth = 420;

            sealed class Page
            {
                public string Title, Crumbs;
                public readonly StackPanel Rows = new StackPanel { Margin = new Thickness(5, 8, 5, 8) }; // (8 above and below: text 14 px from the glass's edge, MenuCheck)
                public readonly DockPanel View = new DockPanel { Background = Brushes.Transparent, LastChildFill = true };
                public readonly List<Border> Keys = new List<Border>();
                public readonly TranslateTransform Move = new TranslateTransform();
                public Border Marked;
                public TextBlock FilterText, Empty;
                public string Filter = "";
                public double Height;
            }

            public MenuWindow(List<Row> rows, Point anchor, bool above, bool left) : this() { Load(rows, anchor, above, left); }

            // A typical app menu with long names (MenuCheck measures its main page against the menu's padded edge)
            internal static Tuple<FrameworkElement, double> Sample()
            {
                ImageSource icon = Icons.Get(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe"), 32);
                var rows = new List<Row>
                {
                    Row.Header(icon, "An application with a very long name that runs on", "3 windows · 1.2 GB"),
                    Row.Title("Windows"),
                    new Row("Show All Windows\tCtrl+Alt+W", () => { }),
                    new Row("A very long window title that goes on and on, well past the edge of the menu", () => { }),
                    Row.Line,
                    new Row("Recent", new List<Row> { new Row("Report.docx", () => { }) }),
                    Row.Buttons(new[] { new Row("Hide", () => { }), new Row("Quit", () => { }) }),
                    Row.Line,
                    new Row("Quit\tAlt+F4", () => { }) { Danger = true },
                };
                var w = new MenuWindow(rows, new Point(100, 100), false, false);
                try { return Tuple.Create((FrameworkElement)w.open[0].View, w.W); }
                finally { w.closing = true; w.Close(); }
            }

            // The window itself, once
            public MenuWindow()
            {
                PassOutside = true;
                GpuSeeThrough = true;
                Topmost = true;
                CustomShape = true;
                Milk = Dropdown.Look[1]; // (the same glass as Control Center)
                Highlight = Dropdown.Look[2];
                Radius = 14;
                Soften = (int)Dropdown.Look[0];
                rest.Tick += (s, e) => { rest.Stop(); if (rested != null && rested.IsMouseOver) OpenSub(rested, false); };
                pages.Clip = clip;
                Root.Children.Add(pages);
                Deactivated += (s, e) => Dismiss();
                PreviewKeyDown += (s, e) => { e.Handled = Press(e.Key == Key.System ? e.SystemKey : e.Key); };
                Closed += (s, e) => { rest.Stop(); shapeRun++; if (kept == this) kept = null; var end = Ended; Ended = null; if (end != null) end(); }; // (closed anyway, e.g. a reload: the next menu makes a new one)
                // Placed before it's first drawn (Width / Height are exact already), so its first glass is read right here
                SourceInitialized += (s, e) =>
                {
                    if (parked) { Left = -30000; Top = 0; return; } // (the kept window, made ahead of its first menu)
                    Point at = Place();
                    Left = at.X; Top = at.Y;
                    GrowFrom = GrowPoint();
                };
                Loaded += (s, e) =>
                {
                    if (parked) // (drawn once off screen: from now on it's shown and waiting)
                    {
                        Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => ShowActivated = true));
                        return;
                    }
                    Shape(main.Height); SpringIn(0.92);
                };
            }

            // A menu's content: every page made and the window sized for the tallest (each menu, in the same window)
            internal void Load(List<Row> rows, Point anchor, bool above, bool left)
            {
                loadRun++;
                closing = false; parked = false;
                Moving = null; Ended = null; // (the last menu's listeners)
                rest.Stop(); rested = null; shapeRun++; slideRun++;
                pages.Children.Clear(); open.Clear(); subs.Clear();
                W = H = shown = 0;
                fromBottom = above; this.anchor = anchor; leftAligned = left;

                main = Build(rows, null, null);
                // every submenu's page, made now: the window is sized once for all of them (no resize while it's open)
                var all = new List<Page> { main };
                Action<Page, List<Row>> addSubs = null;
                addSubs = (pg, list) =>
                {
                    foreach (Row r in list.Where(x => x.Sub != null && !subs.ContainsKey(x)))
                    {
                        Page sp = Build(r.Sub, Plain(r.Text), string.IsNullOrEmpty(pg.Crumbs) ? (pg.Title ?? "") : pg.Crumbs + " › " + pg.Title);
                        subs[r] = sp;
                        all.Add(sp);
                        addSubs(sp, r.Sub);
                    }
                };
                addSubs(main, rows);
                foreach (Page pg in all) pg.View.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
                W = Math.Min(MaxWidth, all.Max(pg => pg.View.DesiredSize.Width));
                double room = SystemParameters.PrimaryScreenHeight - 8;
                foreach (Page pg in all) pg.Height = Math.Min(room, Measure(pg));
                H = all.Max(pg => pg.Height);

                pages.Width = W; pages.Height = H;
                Add(main);
                open.Add(main);
                GlassWidth = W;
                Root.Height = H;
                Height = H + 2 * Shadow;
            }

            // Where the window goes for this menu (its top-left, WPF units)
            Point Place()
            {
                double sw = SystemParameters.PrimaryScreenWidth, x, h0 = main.Height;
                if (Beside != 0)
                {
                    x = Beside > 0 ? anchor.X - Shadow : anchor.X - Width + Shadow;
                    return new Point(Math.Max(4 - Shadow, Math.Min(sw - Width + Shadow - 4, x)), Math.Max(4, Math.Min(SystemParameters.PrimaryScreenHeight - 4 - H, anchor.Y - h0 / 2)) - Shadow);
                }
                x = leftAligned ? anchor.X - Shadow : anchor.X - Width / 2;
                return new Point(Math.Max(4 - Shadow, Math.Min(sw - Width + Shadow - 4, x)), fromBottom ? anchor.Y - Height + Shadow : anchor.Y - Shadow);
            }
            // it pops out of the cursor / the Dock icon
            Point GrowPoint() { return new Point(Math.Max(0, Math.Min(1, (anchor.X - Left) / Width)), Math.Max(0, Math.Min(1, (anchor.Y - Top) / Height))); }

            // The kept window, already shown off screen: its glass is read where the menu goes, then it moves in and springs
            internal void Reopen()
            {
                int run = loadRun;
                Point at = Place();
                ApplyColour(false);
                UpdateLayout(); // (the new pages, laid out before it moves in)
                ReadGlassFor(new Rect(at.X, at.Y, Width, Height), () =>
                {
                    if (run != loadRun || closing) return;
                    Left = at.X; Top = at.Y;
                    GrowFrom = GrowPoint();
                    Shape(main.Height);
                    SpringIn(0.92);
                    Activate();
                });
            }

            // A menu ends (folded, picked, or replaced by the next): its listeners hear once; the kept window parks
            internal event Action Ended;
            internal void Finish()
            {
                closing = true;
                rest.Stop(); shapeRun++; slideRun++;
                var end = Ended; Ended = null; Moving = null;
                if (end != null) end();
                if (!Kept) { Close(); return; }
                parked = true;
                Left = -30000;
                pages.Children.Clear(); open.Clear(); subs.Clear(); // (its pictures and pages go with the menu)
            }

            static string Plain(string text) { int tab = text.IndexOf('\t'); return tab >= 0 ? text.Substring(0, tab) : text; }

            double Measure(Page pg)
            {
                pg.View.Measure(new Size(W > 0 ? W : double.PositiveInfinity, double.PositiveInfinity));
                return pg.View.DesiredSize.Height;
            }

            void Add(Page pg)
            {
                pg.View.Width = W;
                pg.View.VerticalAlignment = fromBottom ? VerticalAlignment.Bottom : VerticalAlignment.Top;
                pg.View.RenderTransform = pg.Move;
                if (!pages.Children.Contains(pg.View)) pages.Children.Add(pg.View);
            }

            // ---- a page: (a submenu's header, then) its rows

            Page Build(List<Row> rows, string title, string crumbs)
            {
                var pg = new Page { Title = title, Crumbs = crumbs };
                if (title != null) pg.View.Children.Add(Header(pg));
                rows = rows.Where((r, i) => r != Row.Line || (i > 0 && rows[i - 1] != Row.Line)).ToList(); // (no doubled separators)
                bool icons = rows.Any(r => r.Icon != null);
                foreach (Row r in rows)
                {
                    if (r.Text == null) { pg.Rows.Children.Add(new Rectangle { Height = 1, Margin = new Thickness(10, 4, 10, 4), Fill = Theme.Faint }); continue; }
                    if (r.Head) { pg.Rows.Children.Add(HeadView(r)); continue; }
                    if (r.Caption) { pg.Rows.Children.Add(new TextBlock { Text = r.Text, FontFamily = Theme.Text, FontSize = 11.5, FontWeight = FontWeights.SemiBold, Foreground = Theme.Secondary, Margin = new Thickness(12, 5, 12, 3) }); continue; }
                    if (r.Chips != null) { if (r.Chips.Count > 0) pg.Rows.Children.Add(ChipsView(pg, r.Chips)); continue; }
                    if (r.Wins != null) { if (r.Wins.Count > 0) pg.Rows.Children.Add(PicturesView(r)); continue; }
                    Row row = r;
                    var b = new Border { CornerRadius = new CornerRadius(5), Padding = new Thickness(12, 5, r.Sub != null ? 10 : 24, 6), Background = Brushes.Transparent, MinWidth = 170, Tag = r };
                    var line = new DockPanel { LastChildFill = true };
                    if (r.Sub != null)
                    {
                        var more = new TextBlock { Text = "›", FontFamily = Theme.Text, FontSize = 15, Foreground = Theme.Secondary, Margin = new Thickness(18, -2, 0, 0) };
                        DockPanel.SetDock(more, System.Windows.Controls.Dock.Right);
                        line.Children.Add(more);
                    }
                    string text = r.Text;
                    int tab = text.IndexOf('\t'); // "Copy\tCtrl+C": the shortcut, right-aligned and grey (macOS)
                    if (tab >= 0)
                    {
                        var shortcut = new TextBlock { Text = text.Substring(tab + 1), FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, Margin = new Thickness(28, 0, 0, 0) };
                        DockPanel.SetDock(shortcut, System.Windows.Controls.Dock.Right);
                        line.Children.Add(shortcut);
                        text = text.Substring(0, tab);
                    }
                    if (icons) // (a column for them on every row, so the texts line up)
                    {
                        var img = new Image { Width = 16, Height = 16, Source = r.Icon, Margin = new Thickness(-3, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
                        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
                        line.Children.Add(img);
                    }
                    line.Children.Add(new TextBlock { Text = text, FontFamily = Theme.Text, FontSize = 13.5, Foreground = r.Danger ? Red : Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis });
                    b.Child = line;
                    b.MouseEnter += (s, e) =>
                    {
                        Mark(pg, b);
                        rest.Stop();
                        rested = row.Sub != null ? b : null;
                        if (rested != null) rest.Start();
                    };
                    b.MouseMove += (s, e) => { if (rested == b) { rest.Stop(); rest.Start(); } }; // (150 ms after the pointer stops on it)
                    b.MouseLeave += (s, e) => { if (rested == b) { rest.Stop(); rested = null; } if (pg.Marked != b) b.Background = Brushes.Transparent; };
                    b.MouseLeftButtonUp += (s, e) => Fire(pg, b);
                    pg.Keys.Add(b);
                    pg.Rows.Children.Add(b);
                }
                if (title != null)
                {
                    pg.Empty = new TextBlock { Text = "No matches", FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Secondary, Margin = new Thickness(12, 6, 12, 8), Visibility = Visibility.Collapsed };
                    pg.Rows.Children.Add(pg.Empty);
                }
                pg.View.Children.Add(pg.Rows);
                return pg;
            }

            // "‹  App › Recent": the chevron (and the whole header) goes back; the typed filter shows on the right
            FrameworkElement Header(Page pg)
            {
                var head = new DockPanel { Height = 32, Margin = new Thickness(5, 7, 5, 0), Background = Brushes.Transparent, Cursor = Cursors.Hand };
                DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);
                var back = new TextBlock { Text = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 12, Foreground = Theme.Primary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(9, 0, 8, 0) };
                head.Children.Add(back);
                pg.FilterText = new TextBlock { FontFamily = Theme.Text, FontSize = 12, Foreground = IconColors.Brush(IconColors.Blue), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 10, 0) };
                DockPanel.SetDock(pg.FilterText, System.Windows.Controls.Dock.Right);
                head.Children.Add(pg.FilterText);
                var crumbs = new TextBlock { FontFamily = Theme.Text, FontSize = 13, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
                if (!string.IsNullOrEmpty(pg.Crumbs)) crumbs.Inlines.Add(new System.Windows.Documents.Run(pg.Crumbs + " › ") { Foreground = Theme.Secondary });
                crumbs.Inlines.Add(new System.Windows.Documents.Run(pg.Title) { Foreground = Theme.Primary, FontWeight = FontWeights.SemiBold });
                head.Children.Add(crumbs);
                head.MouseEnter += (s, e) => head.Background = Theme.FillHover;
                head.MouseLeave += (s, e) => head.Background = Brushes.Transparent;
                head.MouseLeftButtonUp += (s, e) => { e.Handled = true; Back(); };
                var line = new Rectangle { Height = 1, Margin = new Thickness(10, 2, 10, 0), Fill = Theme.Faint };
                DockPanel.SetDock(line, System.Windows.Controls.Dock.Top);
                var top = new StackPanel();
                DockPanel.SetDock(top, System.Windows.Controls.Dock.Top);
                top.Children.Add(head);
                top.Children.Add(line);
                return top;
            }

            static readonly Brush Red = Freeze(new SolidColorBrush(Color.FromRgb(255, 69, 58)));
            static Brush Freeze(Brush b) { b.Freeze(); return b; }

            Page Front { get { return open[open.Count - 1]; } }

            void Mark(Page pg, Border b)
            {
                if (pg.Marked != null && pg.Marked != b && !pg.Marked.IsMouseOver) pg.Marked.Background = ((Row)pg.Marked.Tag).Chip ? Theme.Fill : Brushes.Transparent;
                pg.Marked = b;
                if (b != null) b.Background = Theme.FillHover;
            }

            void Fire(Page pg, Border b)
            {
                var row = (Row)b.Tag;
                if (row.Sub != null) { rest.Stop(); OpenSub(b, false); return; }
                Dismiss();
                try { if (row.Run != null) row.Run(); } catch (Exception ex) { Log.Write("menu row: " + ex.GetType().Name + " in " + ex.TargetSite); } // (not the message: rows open files, it can hold their paths)
            }

            // Keyboard: arrows move, Right / Enter open a submenu, Left / Esc go back, Enter picks; in the main menu a letter
            // jumps to the next row starting with it, in a submenu letters filter it (Backspace takes one off)
            internal bool Press(Key k)
            {
                Page pg = Front;
                bool inSub = open.Count > 1;
                var keys = pg.Keys.Where(b => b.Visibility == Visibility.Visible && ((UIElement)b.Parent).Visibility == Visibility.Visible).ToList(); // (a filter hides rows, and chips with their row)
                int at = keys.IndexOf(pg.Marked), n = keys.Count;
                if (k == Key.Escape)
                {
                    if (inSub && pg.Filter.Length > 0) SetFilter(pg, "");
                    else if (inSub) Back();
                    else Dismiss();
                    return true;
                }
                if (k == Key.Left && inSub && (pg.Marked == null || !((Row)pg.Marked.Tag).Chip || at == 0)) { Back(); return true; }
                if (k == Key.Back && inSub) { if (pg.Filter.Length > 0) SetFilter(pg, pg.Filter.Substring(0, pg.Filter.Length - 1)); else Back(); return true; }
                if (n == 0) return false;
                if (k == Key.Down || k == Key.Tab) { Mark(pg, keys[(at + 1) % n]); return true; }
                if (k == Key.Up) { Mark(pg, keys[at <= 0 ? n - 1 : at - 1]); return true; }
                if (k == Key.Right && pg.Marked != null && ((Row)pg.Marked.Tag).Sub != null) { OpenSub(pg.Marked, true); return true; }
                if (k == Key.Right && pg.Marked != null && at < n - 1 && ((Row)pg.Marked.Tag).Chip) { Mark(pg, keys[at + 1]); return true; }
                if (k == Key.Left && pg.Marked != null && at > 0 && ((Row)pg.Marked.Tag).Chip) { Mark(pg, keys[at - 1]); return true; }
                if ((k == Key.Enter || k == Key.Space) && pg.Marked != null)
                {
                    if (((Row)pg.Marked.Tag).Sub != null) { OpenSub(pg.Marked, true); return true; }
                    Fire(pg, pg.Marked);
                    return true;
                }
                string letter = k >= Key.A && k <= Key.Z ? k.ToString().ToLowerInvariant() : k >= Key.D0 && k <= Key.D9 ? ((char)('0' + (k - Key.D0))).ToString() : null;
                if (letter == null) return false;
                if (inSub) { SetFilter(pg, pg.Filter + letter); return true; }
                for (int i = 1; i <= n; i++)
                {
                    Border b = keys[(at + i + n) % n];
                    if (((Row)b.Tag).Text.TrimStart().StartsWith(letter, StringComparison.OrdinalIgnoreCase)) { Mark(pg, b); return true; }
                }
                return true;
            }

            // Shows only the submenu's rows containing the filter (separators and titles hide while filtering); the glass
            // glides to the new height
            void SetFilter(Page pg, string filter)
            {
                pg.Filter = filter;
                pg.FilterText.Text = filter.Length > 0 ? "“" + filter + "”" : "";
                int shownRows = 0;
                foreach (UIElement c in pg.Rows.Children)
                {
                    if (c == pg.Empty) continue;
                    var b = c as Border;
                    bool keep = filter.Length == 0 || (b != null && b.Tag is Row && !((Row)b.Tag).Chip && Plain(((Row)b.Tag).Text).IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0);
                    c.Visibility = keep ? Visibility.Visible : Visibility.Collapsed;
                    if (keep && b != null) shownRows++;
                }
                pg.Empty.Visibility = filter.Length > 0 && shownRows == 0 ? Visibility.Visible : Visibility.Collapsed;
                Mark(pg, pg.Keys.FirstOrDefault(b => b.Visibility == Visibility.Visible));
                pg.Height = Math.Min(H, Measure(pg));
                ShapeTo(pg.Height);
            }

            // ---- sliding in place

            void OpenSub(Border b, bool keyboard)
            {
                Page next;
                if (closing || b == null || !subs.TryGetValue((Row)b.Tag, out next) || open.Contains(next)) return;
                Page from = Front;
                Add(next);
                next.View.Visibility = Visibility.Visible;
                open.Add(next);
                if (next.Filter.Length > 0) SetFilter(next, "");
                Mark(next, keyboard ? next.Keys.FirstOrDefault() : null);
                Slide(from, next, true);
            }

            void Back()
            {
                if (open.Count < 2 || closing) return;
                Page gone = Front, to = open[open.Count - 2];
                open.RemoveAt(open.Count - 1);
                to.View.Visibility = Visibility.Visible;
                Slide(gone, to, false);
            }

            // forward: "to" comes in from the right, "from" moves a little left and fades; back: the reverse
            void Slide(Page from, Page to, bool forward)
            {
                if (Moving != null) Moving(); // (live pictures step aside: DWM draws them where they were, not where the slide is)
                int run = ++slideRun;
                from.View.IsHitTestVisible = false;
                to.View.IsHitTestVisible = true;
                ShapeTo(to.Height);
                if (!Motion.On("menus"))
                {
                    to.Move.BeginAnimation(TranslateTransform.XProperty, null); to.Move.X = 0; to.View.Opacity = 1;
                    Done(from, forward);
                    return;
                }
                var d = TimeSpan.FromMilliseconds(Motion.Ms("menus", 320));
                if (forward) to.Move.X = W;
                else { to.Move.X = -W * 0.3; to.View.Opacity = 0; }
                to.Move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(0, d) { EasingFunction = Motion.Standard });
                to.View.BeginAnimation(OpacityProperty, new DoubleAnimation(1, d) { EasingFunction = Motion.Standard });
                var leave = new DoubleAnimation(forward ? -W * 0.3 : W, d) { EasingFunction = Motion.Standard };
                leave.Completed += (s, e) => { if (run == slideRun) Done(from, forward); };
                from.Move.BeginAnimation(TranslateTransform.XProperty, leave);
                if (forward) from.View.BeginAnimation(OpacityProperty, new DoubleAnimation(0, d) { EasingFunction = Motion.Standard });
            }

            // after a slide: a page left behind is hidden (kept for Back); one gone back from leaves the window
            void Done(Page from, bool forward)
            {
                if (open.Contains(from) && from != Front) { from.View.Visibility = Visibility.Hidden; return; }
                if (open.Contains(from)) return;
                from.Move.BeginAnimation(TranslateTransform.XProperty, null); from.Move.X = 0;
                from.View.BeginAnimation(OpacityProperty, null); from.View.Opacity = 1;
                pages.Children.Remove(from.View);
                if (from.Filter.Length > 0) SetFilterQuiet(from);
            }
            void SetFilterQuiet(Page pg) { pg.Filter = ""; pg.FilterText.Text = ""; foreach (UIElement c in pg.Rows.Children) c.Visibility = c == pg.Empty ? Visibility.Collapsed : Visibility.Visible; pg.Height = Math.Min(H, Measure(pg)); }

            // ---- the glass's shape: h tall, at the top of the window (or the bottom when it opened upwards)

            Rect ShapeRect(double h) { return fromBottom ? new Rect(0, H - h, W, h) : new Rect(0, 0, W, h); }
            protected override Rect HitArea { get { return ShapeRect(shown); } }

            void Shape(double h, bool cut = true)
            {
                shown = h;
                clip.Rect = ShapeRect(h);
                if (IsLoaded) PlaceGlassAt(ShapeRect(h), Radius, cut);
            }

            void ShapeTo(double h)
            {
                int run = ++shapeRun;
                double from = shown;
                if (!IsLoaded || closing || Math.Abs(h - from) < 0.5 || !Motion.On("menus")) { Shape(h); return; }
                int ms = Motion.Ms("menus", 320);
                var clock = System.Diagnostics.Stopwatch.StartNew();
                CutTo(fromBottom ? new Rect(0, H - Math.Max(from, h), W, Math.Max(from, h)) : new Rect(0, 0, W, Math.Max(from, h))); // (the window's shape once, for the whole glide)
                EventHandler tick = null;
                tick = (s, e) =>
                {
                    if (run != shapeRun) { CompositionTarget.Rendering -= tick; return; }
                    double t = Math.Min(1, clock.Elapsed.TotalMilliseconds / ms);
                    Shape(from + (h - from) * Motion.Standard.Ease(t), false);
                    if (t >= 1) { CompositionTarget.Rendering -= tick; Shape(h); }
                };
                CompositionTarget.Rendering += tick;
            }

            // The Dock's header: the app's icon, its name, and a grey line (windows, memory)
            static FrameworkElement HeadView(Row r)
            {
                var g = new DockPanel { Margin = new Thickness(10, 6, 14, 8) };
                if (r.Icon != null)
                {
                    var img = new Image { Width = 32, Height = 32, Source = r.Icon, Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
                    RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
                    g.Children.Add(img);
                }
                var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                text.Children.Add(new TextBlock { Text = r.Text, FontFamily = Theme.Text, FontSize = 14, FontWeight = FontWeights.SemiBold, Foreground = Theme.Primary, TextTrimming = TextTrimming.CharacterEllipsis, HorizontalAlignment = HorizontalAlignment.Left, MaxWidth = 220 });
                if (!string.IsNullOrEmpty(r.Detail))
                {
                    var detail = new TextBlock { Text = r.Detail, FontFamily = Theme.Text, FontSize = 12, Foreground = Theme.Secondary, Margin = new Thickness(0, 1, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis };
                    text.Children.Add(detail);
                    Func<string> later = r.DetailLater;
                    if (later != null) System.Threading.ThreadPool.QueueUserWorkItem(_ =>
                    {
                        string got = null;
                        try { got = later(); } catch (Exception e) { Log.Write("menu header: " + e.GetType().Name); }
                        if (got != null) detail.Dispatcher.BeginInvoke(new Action(() => detail.Text = got));
                    });
                }
                g.Children.Add(text);
                return g;
            }

            // Buttons side by side, equal widths; with icons they're tiles (icon over the text), else pills
            event Action Moving; // a page slide or the fold starts

            // Live pictures of an app's windows, three to a line; a click brings that window up. DWM draws each picture
            // over its box in screen space, so it can't follow a scale or a slide: pictures go while the menu moves and come
            // back once it has been still for 340 ms (its spring in is 180, a page slide 320); until then the box shows the
            // app's icon. A minimized window has no picture: its icon stays.
            FrameworkElement PicturesView(Row r)
            {
                const double W = 96, H = 60;
                var grid = new System.Windows.Controls.Primitives.UniformGrid { Columns = Math.Min(3, r.Wins.Count), Margin = new Thickness(6, 4, 6, 6), HorizontalAlignment = HorizontalAlignment.Left };
                var thumbs = new Dictionary<Border, IntPtr>();
                var boxes = new List<KeyValuePair<Border, IntPtr>>();
                foreach (IntPtr h in r.Wins)
                {
                    IntPtr win = h;
                    var box = new Border { Width = W, Height = H, CornerRadius = new CornerRadius(6), Background = Theme.Faint };
                    int pid; Native.GetWindowThreadProcessId(win, out pid);
                    string exe = Native.ProcessPath(pid);
                    if (exe != null) box.Child = new Image { Source = Icons.Get(exe, 32), Width = 24, Height = 24, Opacity = 0.7 };
                    string title = Native.Title(win);
                    var name = new TextBlock { Text = string.IsNullOrEmpty(title) ? "Window" : title, FontFamily = Theme.Text, FontSize = 11, Foreground = Theme.Secondary, TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = W, Margin = new Thickness(0, 4, 0, 0) };
                    var cell = new StackPanel { Margin = new Thickness(3), Background = Brushes.Transparent, Cursor = Cursors.Hand };
                    cell.Children.Add(box); cell.Children.Add(name);
                    cell.MouseEnter += (s, e) => name.Foreground = Theme.Primary;
                    cell.MouseLeave += (s, e) => name.Foreground = Theme.Secondary;
                    cell.MouseLeftButtonUp += (s, e) => { e.Handled = true; Dismiss(); try { if (r.Pick != null) r.Pick(win); } catch (Exception ex) { Log.Write("menu picture: " + ex.GetType().Name); } };
                    grid.Children.Add(cell);
                    boxes.Add(new KeyValuePair<Border, IntPtr>(box, win));
                }
                Action drop = () => { foreach (IntPtr t in thumbs.Values) Native.DwmUnregisterThumbnail(t); thumbs.Clear(); };
                var still = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(340) };
                still.Tick += (s, e) =>
                {
                    still.Stop();
                    if (closing || !grid.IsVisible || !IsVisible) return;
                    double dpi = Dpi;
                    foreach (var kv in boxes)
                    {
                        Border box = kv.Key;
                        if (Native.IsIconic(kv.Value)) continue;
                        IntPtr t;
                        if (!thumbs.TryGetValue(box, out t))
                        {
                            if (Native.DwmRegisterThumbnail(Handle, kv.Value, out t) != 0) continue;
                            thumbs[box] = t;
                        }
                        Rect b = box.TransformToAncestor(this).TransformBounds(new Rect(box.RenderSize));
                        SIZE src;
                        double sw = b.Width, sh = b.Height;
                        if (Native.DwmQueryThumbnailSourceSize(t, out src) == 0 && src.cx > 0 && src.cy > 0)
                        {
                            double k = Math.Min(b.Width / src.cx, b.Height / src.cy);
                            sw = src.cx * k; sh = src.cy * k;
                        }
                        double x = b.Left + (b.Width - sw) / 2, y = b.Top + (b.Height - sh) / 2;
                        var props = new DWM_THUMBNAIL_PROPERTIES
                        {
                            dwFlags = 0x1 | 0x4 | 0x8 | 0x10, // destination, opacity, visible, client-area-only
                            rcDestination = new RECT { Left = (int)(x * dpi), Top = (int)(y * dpi), Right = (int)((x + sw) * dpi), Bottom = (int)((y + sh) * dpi) },
                            opacity = 255, fVisible = true, fSourceClientAreaOnly = false
                        };
                        Native.DwmUpdateThumbnailProperties(t, ref props);
                        if (box.Child != null) box.Child.Visibility = Visibility.Hidden; // (the picture covers the box: no icon showing at its corners)
                    }
                };
                Action settle = () => { drop(); foreach (var kv in boxes) if (kv.Key.Child != null) kv.Key.Child.Visibility = Visibility.Visible; still.Stop(); if (!closing) still.Start(); };
                grid.IsVisibleChanged += (s, e) => settle();
                Moving += () => settle();
                Ended += () => { still.Stop(); drop(); };
                return grid;
            }

            FrameworkElement ChipsView(Page pg, List<Row> chips)
            {
                bool tiles = chips.Any(c => c.Icon != null);
                var grid = new System.Windows.Controls.Primitives.UniformGrid { Rows = 1, Columns = chips.Count, Margin = new Thickness(3, 3, 3, 4) };
                foreach (Row c in chips)
                {
                    c.Chip = true;
                    var face = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center };
                    if (c.Icon != null)
                    {
                        var img = new Image { Width = 20, Height = 20, Source = c.Icon, Margin = new Thickness(0, 0, 0, 4) };
                        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
                        face.Children.Add(img);
                    }
                    face.Children.Add(new TextBlock { Text = c.Text, FontFamily = Theme.Text, FontSize = tiles ? 11.5 : 12.5, Foreground = c.Danger ? Red : Theme.Primary, HorizontalAlignment = HorizontalAlignment.Center });
                    var b = new Border { CornerRadius = new CornerRadius(8), Background = Theme.Fill, Margin = new Thickness(2), Padding = tiles ? new Thickness(10, 8, 10, 7) : new Thickness(12, 5, 12, 6), MinWidth = tiles ? 62 : 0, Child = face, Tag = c };
                    b.MouseEnter += (s, e) => { Mark(pg, b); rested = null; rest.Stop(); };
                    b.MouseLeave += (s, e) => b.Background = Theme.Fill;
                    b.MouseLeftButtonUp += (s, e) => Fire(pg, b);
                    pg.Keys.Add(b);
                    grid.Children.Add(b);
                }
                return grid;
            }

            internal bool Holds(POINT p)
            {
                RECT r;
                IntPtr h = new WindowInteropHelper(this).Handle;
                return h != IntPtr.Zero && Native.GetWindowRect(h, out r) && p.X >= r.Left && p.X < r.Right && p.Y >= r.Top && p.Y < r.Bottom;
            }
            internal void FoldAway() { Fold(); }

            void Dismiss() { Fold(); }

            void Fold()
            {
                if (closing) return;
                closing = true;
                rest.Stop();
                if (Moving != null) Moving();
                int run = loadRun;
                SpringOut(0.96, () => { if (run == loadRun) Finish(); }); // (not if the window already holds the next menu)
            }

            // Self-check (no window shown): pages for every submenu, the breadcrumb, the filter and the keys
            internal static string Check()
            {
                var deep = new List<Row> { new Row("Deep one", () => { }) };
                var recent = new List<Row> { new Row("Report.docx", () => { }), new Row("Notes.txt", () => { }), Row.Line, new Row("More", deep) };
                var w = new MenuWindow(new List<Row> { new Row("Open", () => { }), new Row("Recent", recent), new Row("Quit\tAlt+F4", () => { }) }, new Point(100, 100), false, false);
                try
                {
                    if (w.subs.Count != 2) return "menu: submenu pages (" + w.subs.Count + ")";
                    Page rp = w.subs[w.subs.Keys.First(r => r.Text == "Recent")], dp = w.subs[w.subs.Keys.First(r => r.Text == "More")];
                    if (rp.Crumbs != "" || dp.Crumbs != "Recent") return "menu: breadcrumb";
                    if (w.W < 170 || w.H < rp.Height || w.H < w.open[0].Height) return "menu: size for every page";
                    w.open.Add(rp);
                    w.Press(Key.N);
                    if (rp.Filter != "n" || rp.Keys.Count(b => b.Visibility == Visibility.Visible) != 1 || rp.Marked == null || ((Row)rp.Marked.Tag).Text != "Notes.txt") return "menu: filter";
                    w.Press(Key.Q);
                    if (rp.Empty.Visibility != Visibility.Visible) return "menu: no matches";
                    w.Press(Key.Escape);
                    if (rp.Filter != "" || rp.Keys.Count(b => b.Visibility == Visibility.Visible) != 3) return "menu: Esc clears the filter";
                    w.Press(Key.Left);
                    if (w.open.Count != 1) return "menu: Left goes back";
                    // The same window, the next menu: nothing of the last one left; a menu's end is heard once, then it parks
                    int ended = 0;
                    w.Ended += () => ended++;
                    w.Load(new List<Row> { new Row("Only", () => { }) }, new Point(0, 0), true, false);
                    if (w.subs.Count != 0 || w.open.Count != 1 || w.pages.Children.Count != 1 || !w.fromBottom) return "menu: the reused window kept the last menu";
                    w.Ended += () => ended++;
                    w.Kept = true; w.Finish(); w.Finish();
                    if (ended != 1 || !w.parked || w.pages.Children.Count != 0) return "menu: a reused window parks, its end heard once";
                    return null;
                }
                finally { w.closing = true; w.Close(); }
            }
        }
    }
}
