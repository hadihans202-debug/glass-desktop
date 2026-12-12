using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Threading;

namespace Glass
{
    // macOS-style app menus (File / Edit / View ... / Window / Help) for the app in front. Three sources, best first:
    // 1. the window's real classic menu (HMENU), read without showing it and fired with WM_COMMAND;
    // 2. ready-made menus per exe that press the app's own keyboard shortcuts (Chrome, Explorer, VS Code...);
    // 3. the top-level names of a modern menu bar through UI Automation (new Notepad, Qt apps); a click opens the app's own menu.
    // Row texts carry the shortcut after a tab: "New Tab\tCtrl+T".
    public static class AppMenus
    {
        public class Menu { public string Title; public Func<List<GlassMenu.Row>> Rows; public Action Open; } // Rows: built when opened (lazy). Open: set instead of Rows for a UIA title (opens the app's own menu) or a top-level classic command.

        // The menus for this window, fast (UI thread): HMENU or ready-made + Window + Help. UIA titles arrive later through 'later' (UI thread) if any.
        public static List<Menu> For(IntPtr hwnd, string exe, Action<List<Menu>> later)
        {
            if (hwnd == IntPtr.Zero || !Native.IsWindow(hwnd)) return new List<Menu>();
            string name = exe == null ? "" : Path.GetFileName(exe).ToLowerInvariant(), cls = Native.ClassOf(hwnd) ?? "";
            if (name == "explorer.exe" && cls != "CabinetWClass") return new List<Menu>(); // (the desktop, the taskbar)
            List<Menu> real = Classic(hwnd, GetMenu(hwnd));
            if (real.Count > 0) return Finish(hwnd, real, null);
            List<Menu> ready = ReadyMade(hwnd, name);
            List<KeyValuePair<string, Action>> titles;
            if (uia.TryGetValue(hwnd, out titles) && titles.Count > 0) return Finish(hwnd, UiaMenus(titles), ready);
            int pid; Native.GetWindowThreadProcessId(hwnd, out pid);
            if (titles == null && UiaAllowed(name, cls, pid))
                StartUia(hwnd, found => { if (later != null && Native.IsWindow(hwnd)) later(Finish(hwnd, UiaMenus(found), ready)); });
            return Finish(hwnd, ready, null);
        }

        // ---------------------------------------------------------------- Window + Help, merged into the app's own if it has them

        static List<Menu> Finish(IntPtr h, List<Menu> menus, List<Menu> alsoSearch)
        {
            Merge(menus, "Window", () => new List<GlassMenu.Row>
            {
                new GlassMenu.Row("Minimize", () => SysCommand(h, 0xF020)),
                new GlassMenu.Row("Zoom", () => SysCommand(h, Native.IsZoomed(h) ? 0xF120 : 0xF030)), // SC_RESTORE / SC_MAXIMIZE
                GlassMenu.Row.Line,
                new GlassMenu.Row("Close Window", () => SysCommand(h, 0xF060)),
            }, false);
            List<Menu> all = alsoSearch == null ? menus : menus.Concat(alsoSearch).ToList();
            Merge(menus, "Help", () => new List<GlassMenu.Row> { new GlassMenu.Row(SearchText, () => AskSearch(all)) }, true);
            return menus;
        }

        const string SearchText = "Search Menus…";

        // mine goes first (Help) or last (Window) in the app's menu of that name; a new Window goes before Help
        static void Merge(List<Menu> menus, string title, Func<List<GlassMenu.Row>> mine, bool first)
        {
            Menu m = menus.FirstOrDefault(x => string.Equals(x.Title, title, StringComparison.OrdinalIgnoreCase));
            if (m == null)
            {
                int help = menus.FindIndex(x => string.Equals(x.Title, "Help", StringComparison.OrdinalIgnoreCase));
                menus.Insert(help >= 0 && title != "Help" ? help : menus.Count, new Menu { Title = title, Rows = mine });
                return;
            }
            Func<List<GlassMenu.Row>> theirs = m.Rows;
            Action open = m.Open;
            m.Open = null;
            m.Rows = () =>
            {
                List<GlassMenu.Row> a = theirs != null ? theirs() : new List<GlassMenu.Row> { new GlassMenu.Row("App's " + m.Title + " Menu…", open) }, b = mine();
                if (first) { var t = a; a = b; b = t; }
                a.Add(GlassMenu.Row.Line);
                a.AddRange(b);
                return Tidy(a);
            };
        }

        static void SysCommand(IntPtr h, int sc) { if (Native.IsWindow(h)) Native.PostMessage(h, 0x112, (IntPtr)sc, IntPtr.Zero); } // WM_SYSCOMMAND

        // ---------------------------------------------------------------- Help > Search Menus

        public static void AskSearch(List<Menu> menus) // (also the app-name menu's "Search Menus…")
        {
            new TextPrompt("Search Menus", "Type part of a menu item's name. Enter searches, Esc cancels.", text =>
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                    GlassMenu.Show(Search(menus, text), new Point(SystemParameters.PrimaryScreenWidth / 2, 30), false)), DispatcherPriority.Background)).Show();
        }

        // Every item whose name holds all the typed words, as "File › New Tab"
        static List<GlassMenu.Row> Search(List<Menu> menus, string query)
        {
            string[] words = query.ToLowerInvariant().Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
            var found = new List<GlassMenu.Row>();
            Func<string, bool> hit = s => words.Length > 0 && words.All(w => s.ToLowerInvariant().Contains(w));
            Action<string, List<GlassMenu.Row>> walk = null;
            walk = (path, rows) =>
            {
                foreach (GlassMenu.Row r in rows)
                {
                    if (r.Text == null || r.Text == SearchText || found.Count >= 30) continue;
                    if (r.Sub != null) { walk(path + " › " + Name(r.Text), r.Sub); continue; }
                    if (hit(Name(r.Text))) found.Add(new GlassMenu.Row(path + " › " + r.Text, r.Run));
                }
            };
            foreach (Menu m in menus)
            {
                if (m.Rows != null) { try { walk(m.Title, m.Rows()); } catch (Exception ex) { Log.Write(ex); } }
                else if (m.Open != null && hit(m.Title)) found.Add(new GlassMenu.Row(m.Title + " Menu", m.Open));
            }
            if (found.Count == 0) found.Add(new GlassMenu.Row("No menu item matches \"" + query.Trim() + "\"", () => { }));
            return found;
        }

        static string Name(string text) { int t = text.IndexOf('\t'); return t < 0 ? text : text.Substring(0, t); }

        // no separator first, last or twice in a row
        static List<GlassMenu.Row> Tidy(List<GlassMenu.Row> rows)
        {
            var r = rows.Where((x, i) => x != GlassMenu.Row.Line || (i > 0 && rows[i - 1] != GlassMenu.Row.Line)).ToList();
            while (r.Count > 0 && r[0] == GlassMenu.Row.Line) r.RemoveAt(0);
            while (r.Count > 0 && r[r.Count - 1] == GlassMenu.Row.Line) r.RemoveAt(r.Count - 1);
            return r;
        }

        // ---------------------------------------------------------------- 1. classic menus (HMENU)

        static List<Menu> Classic(IntPtr h, IntPtr bar)
        {
            var menus = new List<Menu>();
            if (bar == IntPtr.Zero || !IsMenu(bar)) return menus;
            int n = Math.Min(GetMenuItemCount(bar), 30);
            for (int i = 0; i < n; i++)
            {
                Item it = ItemAt(bar, i);
                if (it == null || it.Text == null || it.Separator) continue; // (an MDI child's icon and buttons are bitmaps)
                IntPtr sub = it.Sub; int index = i; uint id = it.Id;
                if (sub != IntPtr.Zero) menus.Add(new Menu { Title = Name(it.Text), Rows = () => Read(h, sub, index, 0, Stopwatch.StartNew()) });
                else if (!it.Disabled) menus.Add(new Menu { Title = Name(it.Text), Open = () => Command(h, id) }); // (a top-level command, no submenu)
            }
            return menus;
        }

        static DateTime busyUntil;

        // A submenu's items, after letting the app fill it (WM_INITMENUPOPUP); grayed items are left out
        static List<GlassMenu.Row> Read(IntPtr h, IntPtr menu, int index, int depth, Stopwatch spent)
        {
            var rows = new List<GlassMenu.Row>();
            if (h != IntPtr.Zero && !Native.IsWindow(h)) return rows;
            IntPtr res;
            // WM_INITMENUPOPUP (SMTO_ABORTIFHUNG), on Glass's UI thread: an app that's busy (not yet "hung") gets 50 ms once,
            // then isn't asked again for 5 s, so reading its menus (or Search Menus) can't freeze the dock and the bar
            if (h != IntPtr.Zero && spent.ElapsedMilliseconds < 400 && DateTime.UtcNow > busyUntil &&
                Native.SendMessageTimeout(h, 0x117, menu, (IntPtr)index, 2, 50, out res) == IntPtr.Zero)
                busyUntil = DateTime.UtcNow.AddSeconds(5);
            int n = Math.Min(GetMenuItemCount(menu), 300);
            for (int i = 0; i < n; i++)
            {
                Item it = ItemAt(menu, i);
                if (it == null) continue;
                if (it.Separator) { rows.Add(GlassMenu.Row.Line); continue; }
                if (it.Text == null || it.Disabled) continue; // (owner-drawn without text, grayed)
                if (it.Sub != IntPtr.Zero)
                {
                    if (depth >= 4) continue;
                    List<GlassMenu.Row> sub = Read(h, it.Sub, i, depth + 1, spent);
                    if (sub.Count > 0) rows.Add(new GlassMenu.Row(it.Text, sub));
                    continue;
                }
                uint id = it.Id;
                rows.Add(new GlassMenu.Row(it.Text, () => Command(h, id)));
            }
            return Tidy(rows);
        }

        static void Command(IntPtr h, uint id)
        {
            if (!Native.IsWindow(h)) return;
            Native.SetForegroundWindow(h);
            Native.PostMessage(h, 0x111, (IntPtr)(int)id, IntPtr.Zero); // WM_COMMAND from a menu
        }

        class Item { public string Text; public bool Separator, Disabled; public uint Id; public IntPtr Sub; }

        static Item ItemAt(IntPtr menu, int pos)
        {
            IntPtr buf = Marshal.AllocHGlobal(1024);
            try
            {
                var mii = new MENUITEMINFO { cbSize = (uint)Marshal.SizeOf(typeof(MENUITEMINFO)), fMask = 0x1 | 0x2 | 0x4 | 0x40 | 0x100, dwTypeData = buf, cch = 511 }; // STATE ID SUBMENU STRING FTYPE
                if (!GetMenuItemInfo(menu, (uint)pos, true, ref mii)) return null;
                var it = new Item { Separator = (mii.fType & 0x800) != 0, Disabled = (mii.fState & 0x3) != 0, Id = mii.wID, Sub = mii.hSubMenu };
                string s = mii.cch > 0 ? Marshal.PtrToStringUni(buf, (int)Math.Min(mii.cch, 511)) : null;
                it.Text = Clean(s);
                if (it.Text != null && (mii.fState & 0x8) != 0) it.Text = "✓ " + it.Text; // MFS_CHECKED
                return it;
            }
            finally { Marshal.FreeHGlobal(buf); }
        }

        // "&File\tCtrl+O" -> "File\tCtrl+O" ("&&" stays one "&"; "\b" right-aligns like a tab); null when nothing is left
        static string Clean(string s)
        {
            if (s == null) return null;
            s = s.Replace('\b', '\t');
            int tab = s.IndexOf('\t');
            string name = (tab < 0 ? s : s.Substring(0, tab)).Replace("&&", "\u0001").Replace("&", "").Replace("\u0001", "&").Trim();
            string keys = tab < 0 ? "" : s.Substring(tab + 1).Trim();
            if (name.Length == 0) return null;
            return keys.Length > 0 ? name + "\t" + keys : name;
        }

        // ---------------------------------------------------------------- 2. ready-made menus that press the app's shortcuts
        // "Title:Item@Keys;-;Item@Keys|Title:..." ("-" is a separator)

        const string Edit = "Edit:Undo@Ctrl+Z;Redo@Ctrl+Y;-;Cut@Ctrl+X;Copy@Ctrl+C;Paste@Ctrl+V;Select All@Ctrl+A";
        const string Zoom = "Actual Size@Ctrl+0;Zoom In@Ctrl+=;Zoom Out@Ctrl+-";
        const string Chromium =
            "File:New Tab@Ctrl+T;New Window@Ctrl+N;New Incognito Window@Ctrl+Shift+N;Reopen Closed Tab@Ctrl+Shift+T;-;Open File…@Ctrl+O;Save Page As…@Ctrl+S;Print…@Ctrl+P;-;Close Tab@Ctrl+W;Close Window@Ctrl+Shift+W" +
            "|" + Edit + ";-;Find…@Ctrl+F" +
            "|View:Reload@Ctrl+R;-;" + Zoom + ";-;Full Screen@F11;-;View Source@Ctrl+U;Developer Tools@Ctrl+Shift+I" +
            "|History:Back@Alt+Left;Forward@Alt+Right;-;Show History@Ctrl+H" +
            "|Bookmarks:Bookmark This Tab…@Ctrl+D;Show Bookmarks Bar@Ctrl+Shift+B;Bookmark Manager@Ctrl+Shift+O" +
            "|Window:Next Tab@Ctrl+Tab;Previous Tab@Ctrl+Shift+Tab;-;Downloads@Ctrl+J;Task Manager@Shift+Esc";

        static readonly Dictionary<string, string> Tables = new Dictionary<string, string>
        {
            { "chrome.exe", Chromium },
            { "msedge.exe", Chromium.Replace("Incognito", "InPrivate").Replace("Bookmarks:", "Favorites:").Replace("Bookmark This Tab…", "Add to Favorites…").Replace("Bookmarks Bar", "Favorites Bar").Replace("Bookmark Manager", "Favorites") },
            { "brave.exe", Chromium.Replace("Incognito", "Private") },
            { "explorer.exe", "File:New Window@Ctrl+N;New Tab@Ctrl+T;New Folder@Ctrl+Shift+N;-;Properties@Alt+Enter;-;Close Tab@Ctrl+W" +
                "|" + Edit + ";-;Rename@F2;Delete@Del|View:Refresh@F5;-;Details Pane@Alt+Shift+P;Preview Pane@Alt+P" +
                "|Go:Back@Alt+Left;Forward@Alt+Right;Up@Alt+Up;-;Address Bar@Alt+D;Search@Ctrl+E|Window:Next Tab@Ctrl+Tab;Previous Tab@Ctrl+Shift+Tab" },
            { "slack.exe", "File:New Message@Ctrl+N;-;Preferences…@Ctrl+,|" + Edit + ";-;Find in Conversation@Ctrl+F;Search@Ctrl+G|View:" + Zoom +
                "|Go:Jump To…@Ctrl+K;All Unreads@Ctrl+Shift+A;-;Back@Alt+Left;Forward@Alt+Right|Help:Keyboard Shortcuts@Ctrl+/" },
            { "claude.exe", "File:Settings…@Ctrl+,|" + Edit },
            { "code.exe", "File:New File@Ctrl+N;New Window@Ctrl+Shift+N;-;Open File…@Ctrl+O;-;Save@Ctrl+S;Save As…@Ctrl+Shift+S;-;Preferences@Ctrl+,;-;Close Editor@Ctrl+W" +
                "|" + Edit + ";-;Find@Ctrl+F;Replace@Ctrl+H;-;Find in Files@Ctrl+Shift+F;Toggle Line Comment@Ctrl+/" +
                "|View:Command Palette…@Ctrl+Shift+P;-;Explorer@Ctrl+Shift+E;Source Control@Ctrl+Shift+G;Run and Debug@Ctrl+Shift+D;Extensions@Ctrl+Shift+X;-;Toggle Sidebar@Ctrl+B;Terminal@Ctrl+`;-;Zoom In@Ctrl+=;Zoom Out@Ctrl+-;-;Full Screen@F11" +
                "|Go:Go to File…@Ctrl+P;Go to Line…@Ctrl+G;Go to Symbol…@Ctrl+Shift+O;Go to Definition@F12;-;Back@Alt+Left;Forward@Alt+Right" +
                "|Run:Start Debugging@F5;Run Without Debugging@Ctrl+F5;Stop Debugging@Shift+F5|Terminal:New Terminal@Ctrl+Shift+`" },
            { "discord.exe", Edit + ";-;Search@Ctrl+F|Go:Quick Switcher@Ctrl+K;-;Previous Channel@Alt+Up;Next Channel@Alt+Down;-;Previous Unread Channel@Alt+Shift+Up;Next Unread Channel@Alt+Shift+Down" +
                "|Voice:Toggle Mute@Ctrl+Shift+M;Toggle Deafen@Ctrl+Shift+D|Help:Keyboard Shortcuts@Ctrl+/" },
            { "vlc.exe", "Media:Open File…@Ctrl+O;Open Folder…@Ctrl+F;Open Network Stream…@Ctrl+N;-;Quit@Ctrl+Q" +
                "|Playback:Play/Pause@Space;Stop@S;-;Previous@P;Next@N;-;Jump Back 10 s@Alt+Left;Jump Forward 10 s@Alt+Right;-;Faster@];Slower@[" +
                "|Audio:Volume Up@Ctrl+Up;Volume Down@Ctrl+Down;Mute@M|Video:Full Screen@F;Take Snapshot@Shift+S|View:Playlist@Ctrl+L" +
                "|Tools:Effects and Filters@Ctrl+E;Media Information@Ctrl+I;-;Preferences@Ctrl+P" },
            { "fdm.exe", "File:New Download…@Ctrl+N|Edit:Paste Link@Ctrl+V;Select All@Ctrl+A;-;Delete@Del" },
            { "notepad.exe", "File:New Tab@Ctrl+N;New Window@Ctrl+Shift+N;Open…@Ctrl+O;-;Save@Ctrl+S;Save As…@Ctrl+Shift+S;Save All@Ctrl+Alt+S;-;Print…@Ctrl+P;-;Close Tab@Ctrl+W" +
                "|" + Edit + ";-;Find…@Ctrl+F;Find Next@F3;Replace…@Ctrl+H;Go To…@Ctrl+G;-;Time/Date@F5|View:Zoom In@Ctrl+=;Zoom Out@Ctrl+-;Restore Default Zoom@Ctrl+0" },
            { "windowsterminal.exe", "Shell:New Tab@Ctrl+Shift+T;New Window@Ctrl+Shift+N;Split Pane@Alt+Shift+D;-;Close Pane@Ctrl+Shift+W;-;Settings@Ctrl+," +
                "|Edit:Copy@Ctrl+Shift+C;Paste@Ctrl+Shift+V;-;Find@Ctrl+Shift+F|View:Command Palette@Ctrl+Shift+P;-;Zoom In@Ctrl+=;Zoom Out@Ctrl+-;Actual Size@Ctrl+0;-;Full Screen@F11" +
                "|Window:Next Tab@Ctrl+Tab;Previous Tab@Ctrl+Shift+Tab" },
        };
        const string Generic = Edit + ";-;Find…@Ctrl+F";

        static List<Menu> ReadyMade(IntPtr h, string exe)
        {
            string table;
            return Parse(h, Tables.TryGetValue(exe, out table) ? table : Generic);
        }

        static List<Menu> Parse(IntPtr h, string table)
        {
            var menus = new List<Menu>();
            foreach (string part in table.Split('|'))
            {
                int colon = part.IndexOf(':');
                var rows = new List<GlassMenu.Row>();
                foreach (string item in part.Substring(colon + 1).Split(';'))
                {
                    if (item == "-") { rows.Add(GlassMenu.Row.Line); continue; }
                    int at = item.LastIndexOf('@');
                    byte[] keys = Vks(item.Substring(at + 1));
                    if (keys == null) throw new FormatException("AppMenus: bad shortcut in " + item);
                    rows.Add(new GlassMenu.Row(item.Substring(0, at) + "\t" + item.Substring(at + 1), () => Press(h, keys)));
                }
                menus.Add(new Menu { Title = part.Substring(0, colon), Rows = () => new List<GlassMenu.Row>(rows) });
            }
            return menus;
        }

        static byte[] Vks(string s)
        {
            var r = new List<byte>();
            foreach (string p in s.Split('+'))
            {
                byte v = Vk(p);
                if (v == 0) return null;
                r.Add(v);
            }
            return r.ToArray();
        }

        static byte Vk(string k)
        {
            switch (k)
            {
                case "Ctrl": return 0x11; case "Shift": return 0x10; case "Alt": return 0x12; case "Win": return 0x5B;
                case "Tab": return 0x09; case "Enter": return 0x0D; case "Esc": return 0x1B; case "Space": return 0x20; case "Del": return 0x2E;
                case "Left": return 0x25; case "Up": return 0x26; case "Right": return 0x27; case "Down": return 0x28;
                case "=": return 0xBB; case "-": return 0xBD; case ",": return 0xBC; case ".": return 0xBE; case "/": return 0xBF; case "`": return 0xC0; case "[": return 0xDB; case "]": return 0xDD;
            }
            if (k.Length == 1 && (char.IsUpper(k[0]) || char.IsDigit(k[0]))) return (byte)k[0];
            int f;
            if (k.Length > 1 && k[0] == 'F' && int.TryParse(k.Substring(1), out f) && f >= 1 && f <= 24) return (byte)(0x6F + f);
            return 0;
        }

        // Brings the window to the front, then presses the chord (after Glass's menu has gone)
        static void Press(IntPtr h, byte[] keys)
        {
            App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
            {
                if (!Native.IsWindow(h) || Glass.Focus.GameHold() != null) return;
                Native.SetForegroundWindow(h);
                foreach (byte k in keys) Key(k, 0);
                for (int i = keys.Length - 1; i >= 0; i--) Key(keys[i], 2);
            }), DispatcherPriority.Background);
        }

        // arrows, Del and Win are extended keys: without the flag an app reading scan codes sees the number pad
        internal static void Key(byte vk, int up) // (shared: Desktops switches desktops with it)
        {
            bool ext = (vk >= 0x21 && vk <= 0x2E) || vk == 0x5B;
            keybd_event(vk, (byte)MapVirtualKey(vk, 0), up | (ext ? 1 : 0), UIntPtr.Zero);
        }

        // ---------------------------------------------------------------- 3. modern menu bars through UI Automation (names only)

        static readonly Dictionary<IntPtr, List<KeyValuePair<string, Action>>> uia = new Dictionary<IntPtr, List<KeyValuePair<string, Action>>>(); // per window; empty = it has none
        static DateTime uiaSince = DateTime.MinValue; // a walk in flight since then
        static readonly HashSet<string> NoUia = new HashSet<string> { "chrome.exe", "msedge.exe", "brave.exe", "slack.exe", "claude.exe", "code.exe", "discord.exe", "explorer.exe" };

        // Never Chromium/Electron (asking them switches their accessibility on, which costs CPU), never Glass itself
        static bool UiaAllowed(string exe, string cls, int pid)
        {
            return !NoUia.Contains(exe) && !cls.StartsWith("Chrome_WidgetWin") && pid != Native.Pid && Glass.Focus.GameHold() == null;
        }

        static List<Menu> UiaMenus(List<KeyValuePair<string, Action>> titles)
        {
            return titles.Select(t => new Menu { Title = t.Key, Open = t.Value }).ToList();
        }

        // Once per window, on a background thread; a walk that hangs is abandoned after 5 s so the next window can still go
        static void StartUia(IntPtr h, Action<List<KeyValuePair<string, Action>>> found)
        {
            if ((DateTime.UtcNow - uiaSince).TotalSeconds < 5) return; // (another walk in flight: this window is tried again next time it comes to the front)
            uiaSince = DateTime.UtcNow;
            var t = new Thread(() =>
            {
                List<KeyValuePair<string, Action>> titles = null;
                try { titles = Uia.Titles(h); } catch (Exception ex) { Log.Write("app menus uia: " + ex.Message); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                {
                    uiaSince = DateTime.MinValue;
                    if (uia.Count > 64) foreach (IntPtr dead in uia.Keys.Where(k => !Native.IsWindow(k)).ToList()) uia.Remove(dead);
                    uia[h] = titles ?? new List<KeyValuePair<string, Action>>();
                    if (uia[h].Count > 0) found(uia[h]);
                }));
            });
            t.IsBackground = true;
            t.Start();
        }

        // Kept apart so UIAutomationClient only loads when a walk really runs
        static class Uia
        {
            public static List<KeyValuePair<string, Action>> Titles(IntPtr h)
            {
                var sw = Stopwatch.StartNew();
                var walker = System.Windows.Automation.TreeWalker.ControlViewWalker;
                var queue = new Queue<KeyValuePair<System.Windows.Automation.AutomationElement, int>>();
                queue.Enqueue(new KeyValuePair<System.Windows.Automation.AutomationElement, int>(System.Windows.Automation.AutomationElement.FromHandle(h), 0));
                int seen = 0;
                while (queue.Count > 0 && sw.ElapsedMilliseconds < 1500 && seen++ < 300)
                {
                    var e = queue.Dequeue();
                    var type = e.Key.Current.ControlType;
                    if (type == System.Windows.Automation.ControlType.TitleBar) continue; // (its "System" menu bar)
                    if (type == System.Windows.Automation.ControlType.MenuBar && e.Key.Current.AutomationId != "SystemMenuBar") return Items(h, e.Key, sw);
                    if (e.Value >= 6) continue;
                    if (e.Value > 0 && e.Key.Current.ClassName.StartsWith("Chrome_")) continue; // (a WebView2 inside: walking it switches Chromium's accessibility on)
                    for (var c = walker.GetFirstChild(e.Key); c != null && sw.ElapsedMilliseconds < 1500; c = walker.GetNextSibling(c))
                        queue.Enqueue(new KeyValuePair<System.Windows.Automation.AutomationElement, int>(c, e.Value + 1));
                }
                return null;
            }

            static List<KeyValuePair<string, Action>> Items(IntPtr h, System.Windows.Automation.AutomationElement bar, Stopwatch sw)
            {
                var list = new List<KeyValuePair<string, Action>>();
                var walker = System.Windows.Automation.TreeWalker.ControlViewWalker;
                for (var c = walker.GetFirstChild(bar); c != null && list.Count < 20 && sw.ElapsedMilliseconds < 1500; c = walker.GetNextSibling(c))
                {
                    string name = c.Current.Name;
                    if (c.Current.ControlType != System.Windows.Automation.ControlType.MenuItem || string.IsNullOrWhiteSpace(name)) continue;
                    var item = c;
                    list.Add(new KeyValuePair<string, Action>(name.Replace("&", ""), () => Open(h, item)));
                }
                return list;
            }

            // Opens the app's own menu under its own menu bar
            static void Open(IntPtr h, System.Windows.Automation.AutomationElement item)
            {
                if (!Native.IsWindow(h) || Glass.Focus.GameHold() != null) return;
                Native.SetForegroundWindow(h);
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    try
                    {
                        object p;
                        if (item.TryGetCurrentPattern(System.Windows.Automation.ExpandCollapsePattern.Pattern, out p)) ((System.Windows.Automation.ExpandCollapsePattern)p).Expand();
                        else if (item.TryGetCurrentPattern(System.Windows.Automation.InvokePattern.Pattern, out p)) ((System.Windows.Automation.InvokePattern)p).Invoke();
                    }
                    catch (Exception ex) { Log.Write("app menus open: " + ex.Message); }
                });
            }
        }

        // ---------------------------------------------------------------- self-check (no windows, no keys)

        public static string Check()
        {
            IntPtr bar = IntPtr.Zero;
            try
            {
                foreach (KeyValuePair<string, string> t in Tables) Parse(IntPtr.Zero, t.Value); // (throws on a shortcut it can't press)
                Parse(IntPtr.Zero, Generic);
                bool keys = Vks("Ctrl+Shift+N").SequenceEqual(new byte[] { 0x11, 0x10, 0x4E }) && Vks("Ctrl+=").SequenceEqual(new byte[] { 0x11, 0xBB })
                    && Vks("Alt+Left").SequenceEqual(new byte[] { 0x12, 0x25 }) && Vks("Shift+F5").SequenceEqual(new byte[] { 0x10, 0x74 }) && Vks("Ctrl+Q+") == null;
                List<Menu> chrome = Finish(IntPtr.Zero, ReadyMade(IntPtr.Zero, "chrome.exe"), null);
                string titles = string.Join(",", chrome.Select(m => m.Title));
                List<GlassMenu.Row> window = chrome.First(m => m.Title == "Window").Rows();
                bool ready = titles == "File,Edit,View,History,Bookmarks,Window,Help" && window.Last().Text == "Close Window" && window[0].Text == "Next Tab\tCtrl+Tab"
                    && ReadyMade(IntPtr.Zero, "unknown.exe")[0].Rows().Any(r => r.Text == "Find…\tCtrl+F")
                    && Finish(IntPtr.Zero, ReadyMade(IntPtr.Zero, "slack.exe"), null).Last().Rows()[0].Text == SearchText;
                bool clean = Clean("&File\tCtrl+O") == "File\tCtrl+O" && Clean("Save && E&xit") == "Save & Exit" && Clean("&") == null && Clean("Op&en\bF3") == "Open\tF3";

                // a classic menu of our own: File > Open… / --- / Gray (grayed) / Recent > Deep & Down / Exit
                bar = CreateMenu();
                IntPtr file = CreatePopupMenu(), recent = CreatePopupMenu();
                AppendMenu(file, 0, (IntPtr)101, "&Open…\tCtrl+O");
                AppendMenu(file, 0x800, IntPtr.Zero, null);
                AppendMenu(file, 0x1, (IntPtr)102, "Gray");
                AppendMenu(recent, 0, (IntPtr)103, "Deep && Down");
                AppendMenu(file, 0x10, recent, "&Recent");
                AppendMenu(file, 0, (IntPtr)104, "E&xit");
                AppendMenu(bar, 0x10, file, "&File");
                AppendMenu(bar, 0, (IntPtr)105, "&Go!");
                List<Menu> real = Finish(IntPtr.Zero, Classic(IntPtr.Zero, bar), null);
                List<GlassMenu.Row> rows = real[0].Rows();
                bool hmenu = string.Join(",", real.Select(m => m.Title)) == "File,Go!,Window,Help" && real[1].Open != null
                    && rows.Count == 4 && rows[0].Text == "Open…\tCtrl+O" && rows[1] == GlassMenu.Row.Line && rows[2].Text == "Recent" && rows[2].Sub.Count == 1
                    && rows[2].Sub[0].Text == "Deep & Down" && rows[3].Text == "Exit";

                List<GlassMenu.Row> s1 = Search(chrome, "reopen tab"), s2 = Search(real, "deep"), s3 = Search(chrome, "zzz");
                bool search = s1.Count == 1 && s1[0].Text == "File › Reopen Closed Tab\tCtrl+Shift+T" && s1[0].Run != null
                    && s2.Count == 1 && s2[0].Text == "File › Recent › Deep & Down" && s3.Count == 1 && s3[0].Text.StartsWith("No menu item");
                bool ok = keys && ready && clean && hmenu && search;
                return (ok ? "PASS" : "FAIL") + " app menus (keys " + keys + ", ready-made " + ready + " [" + titles + "], clean " + clean + ", hmenu " + hmenu + ", search " + search + ")";
            }
            catch (Exception ex) { return "FAIL app menus: " + ex.Message; }
            finally { if (bar != IntPtr.Zero) DestroyMenu(bar); }
        }

        // ---------------------------------------------------------------- Win32

        [StructLayout(LayoutKind.Sequential)]
        struct MENUITEMINFO
        {
            public uint cbSize, fMask, fType, fState, wID;
            public IntPtr hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData, dwTypeData;
            public uint cch;
            public IntPtr hbmpItem;
        }

        [DllImport("user32.dll")] static extern IntPtr GetMenu(IntPtr h);
        [DllImport("user32.dll")] static extern bool IsMenu(IntPtr m);
        [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr m);
        [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetMenuItemInfoW")] static extern bool GetMenuItemInfo(IntPtr m, uint item, bool byPosition, ref MENUITEMINFO mii);
        [DllImport("user32.dll")] static extern IntPtr CreateMenu();
        [DllImport("user32.dll")] static extern IntPtr CreatePopupMenu();
        [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "AppendMenuW")] static extern bool AppendMenu(IntPtr m, uint flags, IntPtr id, string text);
        [DllImport("user32.dll")] static extern bool DestroyMenu(IntPtr m);
        [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
        [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, int flags, UIntPtr extra);
    }
}
