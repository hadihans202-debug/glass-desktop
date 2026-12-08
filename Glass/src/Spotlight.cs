// Spotlight (Alt+Space): a glass search bar for apps and files, like macOS. Files come from Windows' own
// search index, so there's no extra indexing.
// Apps grid (Alt+F1 or the dock): a full-screen glass grid of every app, with search.
using System;
using System.Collections.Generic;
using System.Data.OleDb;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public class Hit
    {
        public string Name, Detail, Icon;
        public string Glyph; // shown when there's no icon (commands, Settings pages, answers)
        public AppEntry App;
        public string File;
        public Action Run;
        public int Score;
    }

    public static class Search
    {
        public static int ScoreName(string name, string q)
        {
            if (string.IsNullOrEmpty(q)) return 0;
            string n = name.ToLowerInvariant();
            q = q.ToLowerInvariant();
            if (n == q) return 120;
            if (n.StartsWith(q)) return 100;
            if (n.Split(' ', '-', '.', '_').Any(w => w.StartsWith(q))) return 75;
            string initials = new string(n.Split(' ', '-', '_').Where(w => w.Length > 0).Select(w => w[0]).ToArray());
            if (initials.StartsWith(q)) return 60;
            if (n.Contains(q)) return 40;
            return 0;
        }

        public static List<Hit> Apps(string q, int max)
        {
            return Catalog.Apps
                .Select(a => new Hit { Name = a.Name, Detail = "App", App = a, Icon = a.Parsing, Score = ScoreName(a.Name, q) + Math.Min(40, Usage.Of(a.Id) * 4) })
                .Where(h => h.Score > Math.Min(40, Usage.Of(h.App.Id) * 4))
                .OrderByDescending(h => h.Score).ThenBy(h => h.Name.Length).Take(max).ToList();
        }

        // Windows Search index: files and folders in your user folder (not AppData) by name or by what's inside;
        // name matches first, newest first
        public static List<Hit> Files(string q, int max)
        {
            var list = new List<Hit>();
            q = q.Trim();
            if (q.Length < 2 || max <= 0) return list;
            string safe = q.Replace("'", "''").Replace("%", "").Replace("[", "");
            string scope = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile).Replace('\\', '/');
            // Name matches in their own query, then content matches for the slots left (one query with OR let new files
            // that merely mention the word fill the TOP and push out the file with that name)
            // Word-prefix matches (CONTAINS), and the path filters below in C#: NOT LIKE '%\AppData\%' in the SQL took ~5 s, this ~0.2 s
            string head = "SELECT TOP " + (max * 8) + " System.ItemPathDisplay, System.ItemNameDisplay FROM SystemIndex WHERE SCOPE='file:" + scope + "' AND ",
                tail = " ORDER BY System.DateModified DESC", word = "'\"" + safe.Replace("\"", "") + "*\"')";
            string byName = "CONTAINS(System.ItemNameDisplay, " + word, byText = "CONTAINS(*, " + word;
            try
            {
                using (var con = new OleDbConnection("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';"))
                {
                    con.Open();
                    foreach (string where in new[] { byName, byText })
                    {
                        if (list.Count >= max) break;
                        using (var cmd = new OleDbCommand(head + where + tail, con))
                        using (OleDbDataReader r = cmd.ExecuteReader())
                            while (r.Read())
                            {
                                string path = r.GetValue(0) as string, name = r.GetValue(1) as string;
                                // dot folders (~\.cache, ~\.vscode) hold tool files, not documents; nor do AppData and node_modules
                                if (path == null || path.IndexOf("\\.", StringComparison.Ordinal) >= 0 || path.IndexOf("\\AppData\\", StringComparison.OrdinalIgnoreCase) >= 0
                                    || path.IndexOf("\\node_modules\\", StringComparison.OrdinalIgnoreCase) >= 0 || list.Any(h => h.File == path)) continue;
                                list.Add(FileHit(path, name));
                                if (list.Count >= max) break;
                            }
                    }
                }
            }
            catch (Exception e)
            {
                Log.Write("search: " + e.Message);
                // shortcut: names at the top of Desktop/Documents/Downloads only, when the index can't be asked
                foreach (string dir in new[] { Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
                                               Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads") })
                    try { list.AddRange(Directory.EnumerateFileSystemEntries(dir, "*" + q + "*").Take(max).Select(p => FileHit(p, null))); } catch { }
            }
            return list.OrderBy(h => ScoreName(h.Name, q) > 0 ? 0 : 1).Take(max).ToList();
        }

        static Hit FileHit(string path, string name)
        {
            string parent = Path.GetDirectoryName(path) ?? "";
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (parent.StartsWith(home, StringComparison.OrdinalIgnoreCase)) parent = "~" + parent.Substring(home.Length);
            return new Hit { Name = name ?? Path.GetFileName(path), Detail = parent, File = path, Icon = path };
        }

        public static void Open(Hit h)
        {
            if (h.Run != null) { h.Run(); return; }
            if (h.App != null) { Catalog.Launch(h.App); return; }
            if (h.File != null) { Usage.Bump(h.File); Catalog.Open(h.File); }
        }

        public static void Reveal(Hit h)
        {
            if (h.File != null) { try { Process.Start("explorer.exe", "/select,\"" + h.File + "\""); } catch { } }
        }
    }

    // Right-click on an app or file in Spotlight or Apps: what Windows' Start menu offers
    public static class AppMenu
    {
        static GlassMenu.Row Row(string text, Action run) { return new GlassMenu.Row(text, run); }

        public static List<GlassMenu.Row> For(Hit h, Action close)
        {
            AppEntry a = h.App;
            string exe = a != null ? a.Exe : h.File != null && h.File.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? h.File : null;
            string where = exe ?? h.File;
            var rows = new List<GlassMenu.Row> { Row("Open", () => { close(); Search.Open(h); }) };
            // Glass runs as admin, so these start as admin without Windows' prompt.
            // Apps: Windows' own "Run as administrator" on the Start entry, so shortcuts keep their arguments
            // (Discord's entry is Update.exe --processStart Discord.exe; starting Update.exe alone would be wrong).
            // Shown when Start offers it: most Store apps do too (WhatsApp, Spotify, Claude), a few don't (Calculator).
            if (a != null && (a.Aumid == null || HasAdminVerb(a)))
                rows.Add(Row("Run as administrator", () => { close(); RunAsAdmin(a); }));
            // Files: no Windows prompt means no publisher check either, so this asks once first
            else if (exe != null)
                rows.Add(Row("Run as administrator…", () =>
                {
                    POINT p;
                    Native.GetCursorPos(out p);
                    GlassMenu.Show(new List<GlassMenu.Row>
                    {
                        Row("Run " + Path.GetFileName(exe) + " as administrator", () =>
                        {
                            close();
                            try { Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true, Verb = "runas", WorkingDirectory = Path.GetDirectoryName(exe) }); }
                            catch (Exception e) { Log.Write(e); }
                        }),
                        Row("Cancel", () => { }),
                    }, new Point(p.X / App.SystemDpi, p.Y / App.SystemDpi), false, true);
                }));
            if (where != null) rows.Add(Row("Open file location", () => { close(); Search.Reveal(new Hit { File = where }); }));
            if (h.File != null) rows.Add(Row("Copy as path", () => Clipboard.SetText("\"" + h.File + "\"")));
            string target = a != null ? a.Parsing : h.File;
            if (target != null) rows.Add(Row("Create Desktop shortcut", () => DesktopShortcut(target, a != null ? a.Name : Path.GetFileNameWithoutExtension(h.File))));
            if (where != null) rows.Add(Row("Properties", () => { close(); Properties(where); }));
            if (a != null && a.Aumid != null && a.Aumid.Contains("!")) // a Store app's own page: reset, repair, background permissions
                rows.Add(Row("App settings", () => { close(); Catalog.Open("ms-settings:appsfeatures-app?" + a.Aumid.Split('!')[0]); }));
            if (a != null)
            {
                rows.Add(GlassMenu.Row.Line);
                rows.Add(Row("Keep in Dock", () => { if (App.Dock != null) App.Dock.Pin(a); }));
                // Store apps uninstall in Settings, desktop apps in Programs and Features (as Windows does)
                rows.Add(Row("Uninstall…", () => { close(); Catalog.Open(a.Aumid != null ? "ms-settings:appsfeatures" : "appwiz.cpl"); }));
            }
            return rows;
        }

        // The Dock's basics, like the taskbar's menu for a pinned app (only for apps in Start)
        public static void DockRows(List<GlassMenu.Row> rows, AppEntry a)
        {
            if (a.Aumid == null || HasAdminVerb(a)) rows.Add(Row("Run as administrator", () => RunAsAdmin(a)));
            rows.Add(Row("Create Desktop shortcut", () => DesktopShortcut(a.Parsing, a.Name)));
            if (a.Exe != null) rows.Add(Row("Open file location", () => Search.Reveal(new Hit { File = a.Exe })));
        }

        // Spotlight and Apps hide when they lose the focus, but their own right-click menu takes it: hide only once the
        // menu is gone and something else is in front (back to the search when the menu was just closed)
        public static void OnDeactivated(Window w, Action hide, Func<bool> hiding)
        {
            if (!GlassMenu.IsOpen) { hide(); return; }
            Action back = null;
            back = () =>
            {
                GlassMenu.MenuClosed -= back;
                w.Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (!w.IsVisible || w.IsActive || hiding()) return; // (hiding: a row opened something; it keeps the focus)
                    if (GlassMenu.IsOpen) { OnDeactivated(w, hide, hiding); return; } // (a follow-up menu: Run as administrator…)
                    int pid;
                    Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out pid);
                    if (pid == Native.Pid) w.Activate(); else hide();
                }));
            };
            GlassMenu.MenuClosed += back;
        }

        // A shortcut on the Desktop, made the way Start makes one (to the app's entry, so Store apps and an app's own
        // arguments work too). target: "shell:AppsFolder\<id>" or a file path. An existing one of that name is kept.
        public static void DesktopShortcut(string target, string name) { Shortcut(target, name, Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)); }
        public static string Shortcut(string target, string name, string folder)
        {
            IntPtr pidl = IntPtr.Zero;
            object link = null;
            try
            {
                string file = Path.Combine(folder, string.Concat(name.Split(Path.GetInvalidFileNameChars())).Trim() + ".lnk");
                if (File.Exists(file)) return file;
                uint attrs;
                if (SHParseDisplayName(target, IntPtr.Zero, out pidl, 0, out attrs) != 0 || pidl == IntPtr.Zero) { Log.Write("desktop shortcut: no such item"); return null; }
                link = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("00021401-0000-0000-C000-000000000046")));
                ((IShellLinkIds)link).SetIDList(pidl);
                ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Save(file, true);
                return file;
            }
            catch (Exception e) { Log.Write(e); return null; }
            finally
            {
                if (pidl != IntPtr.Zero) System.Runtime.InteropServices.Marshal.FreeCoTaskMem(pidl);
                if (link != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(link);
            }
        }

        // Windows' Properties window for a file or program
        static void Properties(string path)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace(Path.GetDirectoryName(path)).ParseName(Path.GetFileName(path));
                if (item != null) item.InvokeVerb("properties");
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
        }

        [System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
        static extern int SHParseDisplayName(string name, IntPtr bindCtx, out IntPtr pidl, uint want, out uint attrs);

        [System.Runtime.InteropServices.ComImport, System.Runtime.InteropServices.Guid("000214F9-0000-0000-C000-000000000046"),
         System.Runtime.InteropServices.InterfaceType(System.Runtime.InteropServices.ComInterfaceType.InterfaceIsIUnknown)]
        interface IShellLinkIds // IShellLinkW, only up to the slot used
        {
            void GetPath(IntPtr file, int cch, IntPtr fd, int flags);
            void GetIDList(out IntPtr pidl);
            void SetIDList(IntPtr pidl);
        }

        // Whether Start's own menu for the app has "Run as administrator" (the verb's name is the only way Windows
        // lists it here). shortcut: matches the English name, add other languages if Windows isn't in English.
        static readonly Dictionary<string, bool> adminVerb = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        static bool HasAdminVerb(AppEntry a)
        {
            bool known;
            if (adminVerb.TryGetValue(a.Id, out known)) return known; // (asking Windows loads every right-click add-on)
            adminVerb[a.Id] = known = AskAdminVerb(a);
            return known;
        }

        static bool AskAdminVerb(AppEntry a)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace("shell:AppsFolder").ParseName(a.Id);
                if (item == null) return false;
                foreach (dynamic v in item.Verbs())
                {
                    string name = v.Name;
                    if (name != null && name.Replace("&", "").Trim().Equals("Run as administrator", StringComparison.OrdinalIgnoreCase)) return true; // (not "Open terminal as administrator")
                }
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
            return false;
        }

        public static void RunAsAdmin(AppEntry a)
        {
            object shell = null;
            try
            {
                shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
                dynamic item = ((dynamic)shell).NameSpace("shell:AppsFolder").ParseName(a.Id);
                if (item == null) { Log.Write("run as admin: no Start entry for " + a.Id); return; }
                item.InvokeVerb("runas");
            }
            catch (Exception e) { Log.Write(e); }
            finally { if (shell != null) System.Runtime.InteropServices.Marshal.ReleaseComObject(shell); }
        }
    }

    // ---------------------------------------------------------------- Spotlight

    public class Spotlight : GlassWindow
    {
        readonly TextBox box = new TextBox();
        readonly StackPanel results = new StackPanel { Margin = new Thickness(6, 0, 6, 6) };
        readonly Border divider = new Border { Height = 1, Background = Theme.Faint, Margin = new Thickness(14, 0, 14, 4), Visibility = Visibility.Collapsed };
        readonly DispatcherTimer typing = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(110) };
        List<Hit> hits = new List<Hit>();
        readonly List<Border> rows = new List<Border>(); // one per hit (results also holds the "Documents" heading)
        int selected;
        int searchId;
        bool hiding, browsing; // browsing: arrowed into the results (Space previews instead of typing)

        public Spotlight()
        {
            Topmost = true;
            GlassWidth = 660;
            Height = 600; // fixed, so typing never resizes (and re-captures) the window; below the results is see-through
            Radius = 24;
            Milk = -0.12;
            Soften = 8;
            var col = new StackPanel();
            var row = new DockPanel { Margin = new Thickness(18, 12, 18, 12) };
            var glyph = new TextBlock { Text = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 20, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 2, 12, 0) };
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
            col.Children.Add(divider);
            col.Children.Add(results);
            Root.Children.Add(col);

            box.TextChanged += (s, e) => { browsing = false; hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Hidden; typing.Stop(); typing.Start(); };
            typing.Tick += (s, e) => { typing.Stop(); Run(box.Text); };
            PreviewKeyDown += OnKey;
            Deactivated += (s, e) => AppMenu.OnDeactivated(this, HideAnimated, () => hiding);
        }

        public void Toggle()
        {
            if (IsVisible && !hiding) { HideAnimated(); return; }
            hiding = false;
            Catalog.Freshen();
            box.Text = "";
            Show(results, new List<Hit>());
            Left = (SystemParameters.PrimaryScreenWidth - Width) / 2;
            Top = SystemParameters.PrimaryScreenHeight * 0.2 - Shadow;
            Show();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(Handle);
            Activate();
            box.Focus();
            Keyboard.Focus(box);
            SpringIn(0.95);
        }

        public void TypeForShot(string s) { box.Text = s; }

        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            hiding = true;
            SpringOut(0.97, () => { Hide(); hiding = false; Native.TrimMemory(); });
        }

        void OnKey(object s, KeyEventArgs e)
        {
            if (e.Key == Key.Escape) { HideAnimated(); e.Handled = true; }
            else if (e.Key == Key.Down && hits.Count > 0) { browsing = true; Select((selected + 1) % hits.Count); e.Handled = true; }
            else if (e.Key == Key.Up && hits.Count > 0) { browsing = true; Select((selected - 1 + hits.Count) % hits.Count); e.Handled = true; }
            else if (e.Key == Key.Space && (browsing || (Keyboard.Modifiers & ModifierKeys.Shift) != 0) && hits.Count > 0 && hits[selected].File != null)
            {
                // Quick Look (the QuickLook app), started as you: Space on a result previews it, like Finder
                string ql = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Programs\QuickLook\QuickLook.exe");
                if (File.Exists(ql)) Native.RunAsUser(ql, Native.Quote(hits[selected].File));
                e.Handled = true;
            }
            else if (e.Key == Key.Enter && hits.Count > 0)
            {
                // Results from a search still running don't count: run the latest query first
                if (typing.IsEnabled) { typing.Stop(); Run(box.Text); }
                e.Handled = true;
                if (hits.Count == 0) return; // the latest text found nothing
                Hit h = hits[Math.Min(selected, hits.Count - 1)];
                HideAnimated();
                if ((Keyboard.Modifiers & ModifierKeys.Control) != 0) Search.Reveal(h); else Search.Open(h);
                e.Handled = true;
            }
        }

        void Run(string q)
        {
            q = q.Trim();
            int id = ++searchId;
            if (Actions.WantsClipboard(q))
            {
                Show(results, new List<Hit>());
                string filter = System.Text.RegularExpressions.Regex.Replace(q, @"^(clip|clipboard|paste)\b\s*", "", System.Text.RegularExpressions.RegexOptions.IgnoreCase); // "clip invoice": only items with "invoice"
                Actions.ClipHistory(filter, list => { if (id == searchId && IsVisible) Show(results, list); });
                return;
            }
            // The answer (math, units, cached currency/definition, a web address) on top, then apps, commands, Settings pages
            // and games by how well they match, then Documents, then "Search the web"
            Hit answer = q.Length == 0 ? null : Actions.Answer(q) ?? Actions.OnlineAnswer(q, false) ?? Actions.UrlHit(q);
            List<Hit> apps = q.Length == 0 ? new List<Hit>() : Search.Apps(q, 5).Concat(Actions.Matches(q)).OrderByDescending(h => h.Score).ThenBy(h => h.Name.Length).Take(6).ToList();
            if (answer != null) apps.Insert(0, answer);
            var web = q.Length == 0 || !Settings.On("spotlight_web", true) ? new List<Hit>() : new List<Hit> { Actions.WebHit(q) };
            bool more = q.Length >= 2 && answer == null; // files or an online answer follow
            Show(results, more ? apps : apps.Concat(web).ToList()); // (the web row waits for them: a quick Enter on it sent a file name to Google)
            if (!more) return;
            bool online = Actions.WantsOnline(q); // currency or "define": ask the web instead of the index
            ThreadPool.QueueUserWorkItem(_ =>
            {
                Hit net = null;
                var files = new List<Hit>();
                Thread.Sleep(online ? 250 : 120); // only what you stopped typing goes to the network / the index (a dropped index query kept running)
                if (id != searchId) return;
                if (online) net = Actions.OnlineAnswer(q, true);
                else
                {
                    var find = Task.Factory.StartNew(() => Search.Files(q, 9 - apps.Count));
                    if (find.Wait(1000)) files = find.Result; // a slow index mustn't leave old results up
                }
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (id != searchId || !IsVisible) return;
                    var top = net == null ? apps : new[] { net }.Concat(apps).ToList();
                    Show(results, top.Concat(files).Concat(web).ToList());
                }));
            });
        }

        void Show(StackPanel panel, List<Hit> list)
        {
            hits = list;
            panel.Children.Clear();
            rows.Clear();
            divider.Visibility = list.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            for (int n = 0; n < list.Count; n++)
            {
                Hit h = list[n];
                int index = n;
                if (h.File != null && (n == 0 || list[n - 1].File == null))
                    panel.Children.Add(new TextBlock { Text = "Documents", FontFamily = Theme.Text, FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Theme.Secondary, Margin = new Thickness(10, 6, 0, 2) });
                var b = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(10, 6, 12, 6), Background = Brushes.Transparent };
                var dp = new DockPanel();
                ImageSource src = Icons.Get(h.Icon, 64);
                FrameworkElement img;
                if (src != null)
                {
                    var im = new Image { Width = 28, Height = 28, Margin = new Thickness(0, 0, 12, 0), Source = src };
                    RenderOptions.SetBitmapScalingMode(im, BitmapScalingMode.HighQuality);
                    img = im;
                }
                else img = new TextBlock { Text = h.Glyph ?? "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 20, Width = 28, Margin = new Thickness(0, 0, 12, 0), Foreground = Theme.Secondary, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                DockPanel.SetDock(img, System.Windows.Controls.Dock.Left);
                var detail = new TextBlock { Text = h.Detail, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Secondary, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 260 };
                DockPanel.SetDock(detail, System.Windows.Controls.Dock.Right);
                dp.Children.Add(img);
                dp.Children.Add(detail);
                dp.Children.Add(new TextBlock { Text = h.Name, FontFamily = Theme.Text, FontSize = 15, Foreground = Theme.Primary, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis });
                b.Child = dp;
                b.MouseEnter += (s, e) => Select(index);
                b.MouseLeftButtonUp += (s, e) => { HideAnimated(); Search.Open(h); };
                b.MouseRightButtonUp += (s, e) =>
                {
                    POINT p;
                    Native.GetCursorPos(out p);
                    double dpi = Dpi;
                    GlassMenu.Show(AppMenu.For(h, HideAnimated), new Point(p.X / dpi, p.Y / dpi), false, true);
                    e.Handled = true;
                };
                panel.Children.Add(b);
                rows.Add(b);
            }
            Select(0);
        }

        // --shot: the right-click menu of the first result
        public void MenuForShot() { if (hits.Count > 0) GlassMenu.Show(AppMenu.For(hits[0], HideAnimated), new Point(Left + 260, Top + 140), false, true); }

        void Select(int n)
        {
            selected = n;
            for (int i = 0; i < rows.Count; i++)
                rows[i].Background = i == n ? Theme.Selected : Brushes.Transparent;
        }
    }

    // ---------------------------------------------------------------- Apps grid (Launchpad)

    public class Launchpad : GlassWindow
    {
        readonly TextBox box = new TextBox();
        readonly WrapPanel grid = new WrapPanel { HorizontalAlignment = HorizontalAlignment.Center };
        readonly ScrollViewer scroll = Theme.Rubber(new ScrollViewer { VerticalScrollBarVisibility = ScrollBarVisibility.Hidden });
        readonly DispatcherTimer typing = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(90) };
        bool hiding;
        string builtFor; // the apps the grid shows (ids and names): rebuilt when any is added, removed, renamed or replaced
        const double TileW = 132, TileH = 128;

        public Launchpad()
        {
            Topmost = true;
            RoundCorners = false;
            SoftwareDraw = true; // (seldom open: its GPU surfaces stayed in the driver's pool = RAM on the integrated GPU)
            AllowsTransparency = false; // full screen anyway; a see-through window this big is copied by the CPU every frame (the lag)
            Milk = -0.18;
            Soften = 10;
            Root.VerticalAlignment = VerticalAlignment.Stretch;
            Sheet.BorderThickness = new Thickness(0);
            Sheet.CornerRadius = new CornerRadius(0);
            Sheet.Background = Brushes.Transparent; // hit-testing everywhere, so clicking empty space closes
            Left = 0; Top = 0;
            Width = SystemParameters.PrimaryScreenWidth;
            Height = SystemParameters.PrimaryScreenHeight;

            var col = new DockPanel { Margin = new Thickness(0, 46, 0, 30) };
            var searchBorder = new Border
            {
                Width = 260, Height = 34, CornerRadius = new CornerRadius(8), Background = Theme.Fill,
                BorderBrush = Theme.Faint, BorderThickness = new Thickness(1), HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 34)
            };
            var sg = new Grid();
            var hint = new TextBlock { Text = "  Search", FontFamily = new FontFamily("Segoe UI Variable Text, Segoe Fluent Icons"), FontSize = 14, Foreground = Theme.Secondary, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, IsHitTestVisible = false };
            box.FontFamily = Theme.Text; box.FontSize = 14; box.Foreground = Theme.Primary; box.CaretBrush = Theme.Primary;
            box.Background = Brushes.Transparent; box.BorderThickness = new Thickness(0); box.VerticalAlignment = VerticalAlignment.Center;
            box.Margin = new Thickness(12, 0, 12, 0); box.FocusVisualStyle = null; box.HorizontalContentAlignment = HorizontalAlignment.Center;
            sg.Children.Add(hint); sg.Children.Add(box);
            searchBorder.Child = sg;
            DockPanel.SetDock(searchBorder, System.Windows.Controls.Dock.Top);
            col.Children.Add(searchBorder);
            grid.MaxWidth = Math.Min(Width - 160, TileW * 8);
            scroll.Content = grid;
            col.Children.Add(scroll);
            Root.Children.Add(col);

            box.TextChanged += (s, e) => { hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Hidden; typing.Stop(); typing.Start(); };
            typing.Tick += (s, e) => { typing.Stop(); Filter(box.Text); };
            Sheet.MouseLeftButtonUp += (s, e) => HideAnimated();
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) { HideAnimated(); e.Handled = true; }
                else if (e.Key == Key.Enter)
                {
                    var first = grid.Children.OfType<FrameworkElement>().FirstOrDefault(c => c.Visibility == Visibility.Visible);
                    if (first != null && first.Tag is AppEntry) { HideAnimated(); Catalog.Launch((AppEntry)first.Tag); }
                    e.Handled = true;
                }
            };
            Deactivated += (s, e) => AppMenu.OnDeactivated(this, HideAnimated, () => hiding);
        }

        public void Toggle()
        {
            if (IsVisible && !hiding) { HideAnimated(); return; }
            hiding = false;
            Catalog.Freshen();
            if (AppsKey() != builtFor) Build();
            box.Text = "";
            Filter("");
            scroll.ScrollToTop();
            Show();
            Native.keybd_event(0x12, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
            Native.SetForegroundWindow(Handle);
            Activate();
            Keyboard.Focus(box);
            SpringIn(1.06);
        }

        void HideAnimated()
        {
            if (hiding || !IsVisible) return;
            hiding = true;
            SpringOut(1.04, () => { Hide(); hiding = false; Native.TrimMemory(); });
        }

        static string AppsKey() { return string.Join("\n", Shown().Select(a => a.Id + "\t" + a.Name)); }

        void Build()
        {
            builtFor = AppsKey();
            grid.Children.Clear();
            foreach (AppEntry a in Shown())
            {
                AppEntry app = a;
                var tile = new StackPanel { Width = TileW, Height = TileH, Tag = app, Background = Brushes.Transparent };
                var img = new Image { Width = 72, Height = 72, Margin = new Thickness(0, 10, 0, 8) };
                RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
                tile.Children.Add(img);
                tile.Children.Add(new TextBlock
                {
                    Text = app.Name, FontFamily = Theme.Text, FontSize = 12.5, Foreground = Theme.Primary, TextAlignment = TextAlignment.Center,
                    TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(8, 0, 8, 0)
                });
                tile.MouseLeftButtonDown += (s, e) => { img.Opacity = 0.6; e.Handled = true; };
                tile.MouseLeftButtonUp += (s, e) => { img.Opacity = 1; HideAnimated(); Catalog.Launch(app); e.Handled = true; };
                tile.MouseLeave += (s, e) => img.Opacity = 1;
                tile.MouseRightButtonUp += (s, e) =>
                {
                    Point p = tile.PointToScreen(new Point(TileW / 2, TileH - 10));
                    double dpi = Dpi;
                    List<GlassMenu.Row> rows = AppMenu.For(new Hit { App = app }, HideAnimated);
                    rows.Add(new GlassMenu.Row("Hide from Apps", () => { Hidden.Add(app.Id); Settings.Set("apps_hidden", string.Join("|", Hidden)); tile.Visibility = Visibility.Collapsed; }));
                    GlassMenu.Show(rows, new Point(p.X / dpi, p.Y / dpi), false);
                    e.Handled = true;
                };
                grid.Children.Add(tile);
                // Icons load just after the grid appears, so opening stays instant
                Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => img.Source = Icons.Get(app.Parsing, 144)));
            }
        }

        // Real apps only: no Windows admin tools, vendor utilities or apps you've hidden
        static HashSet<string> hidden;
        static HashSet<string> Hidden
        {
            get
            {
                if (hidden == null) hidden = new HashSet<string>(Settings.Get("apps_hidden", "").Split('|').Where(x => x.Length > 0), StringComparer.OrdinalIgnoreCase);
                return hidden;
            }
        }

        static List<AppEntry> Shown() { return Catalog.Apps.Where(a => !a.Tool && !Hidden.Contains(a.Id)).ToList(); }

        void Filter(string q)
        {
            q = q.Trim();
            foreach (FrameworkElement tile in grid.Children)
            {
                var app = tile.Tag as AppEntry;
                tile.Visibility = !Hidden.Contains(app.Id) && (q.Length == 0 || Search.ScoreName(app.Name, q) > 0) ? Visibility.Visible : Visibility.Collapsed;
            }
        }
    }
}
