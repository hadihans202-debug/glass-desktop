// macOS-style notifications. Windows lets Glass read the notifications apps send (the same list as Windows'
// notification center), so Glass shows them as glass banners at the top right under the menu bar, and the clock
// opens a glass Notification Center with them grouped by app. Windows' own banners are switched off per app while
// Glass runs (so nothing shows twice) and switched back on when Glass quits. Do Not Disturb pauses the banners.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using Microsoft.Win32;
using Windows.UI.Notifications;
using Windows.UI.Notifications.Management;

namespace Glass
{
    public class Note
    {
        public uint Id;
        public string App, Aumid, Title, Body;
        public DateTime When;
        public DateTime Received;
        public string Delivery;
        public bool DuringGame, CatchUpUnread;
    }

    public static class Notify
    {
        static UserNotificationListener listener;
        static readonly History history = new History(System.Diagnostics.Process.GetCurrentProcess().StartTime.ToUniversalTime());
        static System.Threading.Timer probe; // kept alive
        public static List<Note> Current = new List<Note>(); // newest first
        public static event Action Changed; // the list changed (the dock's red dots)
        internal static int CatchUpCount { get; private set; }
        static readonly Dictionary<string, long> later = new Dictionary<string, long>(StringComparer.Ordinal);
        static string ReminderId(Note note) { return note.Id + ":" + note.When.ToUniversalTime().Ticks; }

        static void LoadReminders()
        {
            foreach (string item in Settings.Get("notification_reminders", "").Split(';').Take(16))
            {
                int at = item.LastIndexOf('=');
                long due;
                if (at > 0 && long.TryParse(item.Substring(at + 1), out due) && due != 0 && due >= -DateTime.MaxValue.Ticks && due <= DateTime.MaxValue.Ticks)
                    later[item.Substring(0, at)] = due;
            }
        }

        static void SaveReminders()
        {
            Settings.Set("notification_reminders", string.Join(";", later.Select(x => x.Key + "=" + x.Value)));
        }

        static void Remind(Note note, DateTime? when)
        {
            string id = ReminderId(note);
            if (!when.HasValue) later.Remove(id);
            else
            {
                if (later.Count >= 16 && !later.ContainsKey(id)) return;
                later[id] = when.Value.ToUniversalTime().Ticks;
            }
            SaveReminders();
            if (hookedCenter != null) hookedCenter.Rebuild();
        }

        static void RemindersDue()
        {
            if (later.Count == 0) return;
            long now = DateTime.UtcNow.Ticks;
            bool changed = false;
            foreach (Note note in Current)
            {
                string key = ReminderId(note);
                long due;
                if (!later.TryGetValue(key, out due) || due < 0 || due > now) continue;
                // A negative due time marks a reminder already presented this run.
                later[key] = -due;
                changed = true;
                if (!Dnd && Focus.Held() == null && Focus.GameHold() == null && !IsPaused(note))
                    Banner.Pop(note);
            }
            foreach (string key in later.Where(x => Math.Abs(x.Value) < now - TimeSpan.TicksPerDay).Select(x => x.Key).ToList())
                changed |= later.Remove(key);
            if (changed) SaveReminders();
        }
        static void Tell() { if (Changed != null) Changed(); }
        const string SettingsKey = @"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

        public static bool Dnd { get { return Settings.On("dnd", false); } set { Settings.Set("dnd", value ? "1" : "0"); } }

        public static void Start()
        {
            LoadReminders();
            Toasts.Index();
            Banner.WatchProgress();
            try
            {
                listener = UserNotificationListener.Current;
                WinRt.Then(listener.RequestAccessAsync(), status =>
                {
                    if (status != UserNotificationListenerAccessStatus.Allowed) { Log.Write("notifications: access " + status); return; }
                    WindowsBanners(false);
                    Poll();
                    // Windows only sends change events to Store apps. Windows saves a notification ~0.3 s before it's in
                    // the list Glass reads, so after a new one is seen the list is read again every 0.2 s for ~2 s.
                    var soon = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };
                    soon.Tick += (s, e) => { soon.Stop(); Poll(); };
                    retry = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(200) };
                    retry.Tick += (s, e) => { retry.Stop(); Poll(); };
                    // 3x a second, read just the newest notification's number from Windows' notification file (cheap),
                    // and read the full list (pulled from Windows piece by piece, costly) only when it changed. (A file
                    // watcher heard nothing most of the time: Windows writes the file through a memory map.)
                    long last = -2;
                    int ticks = 0;
                    probe = new System.Threading.Timer(_ =>
                    {
                        // a fullscreen game or video in front, or the screen off: every ~2 s (no banner shows anyway)
                        if (++ticks % 7 != 0 && (!Spectrum.ScreenIsOn || Native.FullscreenInFront())) return;
                        long k = Photos.Latest();
                        if (k < 0 || k == last) return;
                        bool first = last == -2, newer = k / 100000 > last / 100000;
                        last = k;
                        if (!first) App.Wpf.Dispatcher.BeginInvoke(new Action(() => { if (newer) retries = 10; if (!soon.IsEnabled) soon.Start(); })); // (a removal: one read)
                    }, null, 300, 300);
                    var t = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(30) }; // safety net (dismissals made elsewhere, an unreadable file)
                    t.Tick += (s, e) => { Poll(); RemindersDue(); };
                    t.Start();
                });
            }
            catch (Exception e) { Log.Write(e); }
        }

        public static void Stop() { WindowsBanners(true); }

        // --shot: read the current list once, changing nothing
        public static void Peek()
        {
            try { listener = UserNotificationListener.Current; Poll(); } catch (Exception e) { Log.Write(e); }
        }

        static bool polling, again; // one read at a time; a change during a read reads once more after
        static DateTime pollStarted;
        static int pollSerial;

        static DispatcherTimer retry;
        static Dictionary<uint, Note> known = new Dictionary<uint, Note>(); // already read, by Windows' id
        static int retries; // reads left after a save, until the new notification shows up in the list

        static void Poll()
        {
            if (polling && (DateTime.UtcNow - pollStarted).TotalSeconds < 10) { again = true; return; } // (a read that never answered is given up after 10 s)
            polling = true;
            pollStarted = DateTime.UtcNow;
            int request = ++pollSerial;
            Action failed = () =>
            {
                if (request != pollSerial) return;
                polling = false; // (it used to block reads for 10 s)
                if (again) { again = false; Poll(); return; } // (a change came in while this read was out)
                if (retry != null && retries > 0) { retries--; retry.Start(); }
            };
            global::Windows.Foundation.IAsyncOperation<IReadOnlyList<UserNotification>> op;
            try { op = listener.GetNotificationsAsync(NotificationKinds.Toast); }
            catch (Exception e) { Log.Write(e); failed(); return; } // (e.g. notification access was taken away)
            // The reads run on a pool thread: a notification's content (n.Notification) can hang inside Windows for 20 s+,
            // which froze the UI thread and set off the freeze guard (stack caught 2026-12-07). Only notifications not
            // seen before are read in full (each read is a slow call into Windows; reading them all made banners late).
            // shortcut: a read that never returns keeps its pool thread; Poll gives up on it after 10 s and reads again.
            Dictionary<uint, Note> seen = known;
            op.Completed = (info, status) => System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                var notes = new List<Note>();
                var still = new Dictionary<uint, Note>();
                try
                {
                    if (status != global::Windows.Foundation.AsyncStatus.Completed) throw new OperationCanceledException(status.ToString());
                    foreach (UserNotification n in info.GetResults())
                    {
                        Note x;
                        if (!seen.TryGetValue(n.Id, out x) || x.When != n.CreationTime.LocalDateTime) x = Read(n);
                        if (x == null) continue;
                        notes.Add(x);
                        still[n.Id] = x;
                    }
                }
                catch (Exception e)
                {
                    if (!(e is OperationCanceledException)) Log.Write(e);
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { failed(); } catch (Exception ex) { Log.Write(ex); } }));
                    return;
                }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { Got(request, notes, still); } catch (Exception e) { Log.Write(e); } }));
            });
        }

        // Back on the UI thread with the poll's notes (newest first after sorting)
        static void Got(int request, List<Note> notes, Dictionary<uint, Note> still)
        {
            if (request != pollSerial) return;
            polling = false;
            if (again) { again = false; App.Wpf.Dispatcher.BeginInvoke(new Action(() => Poll())); }
            known = still;
            Banner.Gone(still); // a call or alarm answered elsewhere: its banner goes too
            notes = notes.OrderByDescending(x => x.When).ToList();
            DateTime received = DateTime.Now;
            var fresh = history.Fresh(notes, received.ToUniversalTime());
            foreach (Note note in notes)
                if (note.Received == default(DateTime)) note.Received = received;
            var banners = new List<Note>();
            if (fresh.Count > 0)
            {
                bool game = Focus.GameHold() != null;
                Focus.Count(fresh);
                string held = Focus.Held();
                foreach (Note note in fresh)
                {
                    note.DuringGame = note.CatchUpUnread = game;
                    if (game) note.Delivery = "Game in fullscreen";
                    else if (IsPaused(note)) note.Delivery = "App banners paused";
                    else if (held != null || !Focus.Allows(note)) note.Delivery = "Focus";
                    else if (SystemToast(note.Aumid)) note.Delivery = "Handled by Windows";
                    else if (banners.Count < 3) { note.Delivery = "Shown as a Glass banner"; banners.Add(note); }
                    else note.Delivery = "Kept in Notification Center";
                }
            }
            CatchUpCount = notes.Count(note => note.CatchUpUnread);
            if (!Current.SequenceEqual(notes))
            {
                Current = notes;
                Tell();
            }
            if (fresh.Count == 0)
            {
                if (retries > 0 && retry != null) { retries--; retry.Start(); } // saved but not listed yet: look again shortly
                return;
            }
            retries = 0;
            WindowsBanners(false, fresh.Select(x => x.Aumid).Where(id => !string.IsNullOrEmpty(id)).Distinct(StringComparer.OrdinalIgnoreCase));
            for (int i = banners.Count - 1; i >= 0; i--) Banner.Pop(banners[i]);
        }

        sealed class History
        {
            readonly DateTime started;
            readonly Dictionary<Tuple<uint, DateTime>, DateTime> ids = new Dictionary<Tuple<uint, DateTime>, DateTime>();
            readonly HashSet<Tuple<string, string, string, DateTime>> origins = new HashSet<Tuple<string, string, string, DateTime>>();
            readonly Dictionary<Tuple<string, string, string>, DateTime> messages = new Dictionary<Tuple<string, string, string>, DateTime>();
            public History(DateTime started) { this.started = started; }

            public List<Note> Fresh(IEnumerable<Note> notes, DateTime now)
            {
                DateTime oldest = now.AddMinutes(-10), recent = now.AddSeconds(-30);
                foreach (var key in ids.Where(p => p.Value < oldest).Select(p => p.Key).ToArray()) ids.Remove(key);
                origins.RemoveWhere(key => key.Item4 < oldest);
                foreach (var key in messages.Where(p => p.Value < recent).Select(p => p.Key).ToArray()) messages.Remove(key);
                var result = new List<Note>();
                foreach (Note note in notes)
                {
                    DateTime created = note.When.ToUniversalTime();
                    if (created <= started || created < oldest) continue;
                    var id = Tuple.Create(note.Id, created);
                    if (ids.ContainsKey(id)) continue;
                    ids.Add(id, created);
                    string app = note.Aumid ?? note.App;
                    var message = Tuple.Create(app, note.Title, note.Body);
                    if (!origins.Add(Tuple.Create(app, note.Title, note.Body, created)) || messages.ContainsKey(message)) continue;
                    messages.Add(message, now);
                    result.Add(note);
                }
                return result;
            }
        }

        public static string ReplayCheck()
        {
            DateTime now = DateTime.UtcNow;
            var replay = new History(now.AddMinutes(-1));
            var first = new Note { Id = 10, When = now, App = "WhatsApp", Title = "Alice", Body = "Hello" };
            var copy = new Note { Id = 11, When = now.AddSeconds(2), App = first.App, Title = first.Title, Body = first.Body };
            var other = new Note { Id = 12, When = now.AddSeconds(2), App = first.App, Title = "Bob", Body = first.Body };
            var later = new Note { Id = 13, When = now.AddSeconds(35), App = first.App, Title = first.Title, Body = first.Body };
            var replayedWithNewId = new Note { Id = 14, When = now, App = first.App, Title = first.Title, Body = first.Body };
            bool ok = replay.Fresh(new[] { first }, now).Count == 1 &&
                replay.Fresh(new Note[0], now.AddSeconds(1)).Count == 0 &&
                replay.Fresh(new[] { first, copy, other }, now.AddSeconds(2)).SequenceEqual(new[] { other }) &&
                replay.Fresh(new[] { replayedWithNewId, later }, now.AddSeconds(35)).SequenceEqual(new[] { later }) &&
                replay.Fresh(new[] { first }, now.AddMinutes(11)).Count == 0;
            return (ok ? "PASS" : "FAIL") + " notification replay: returning IDs and quick reissues stay silent while distinct alerts pass";
        }

        static Note Read(UserNotification n)
        {
            try
            {
                var binding = n.Notification.Visual.GetBinding(KnownNotificationBindings.ToastGeneric);
                var texts = binding != null ? binding.GetTextElements().Select(t => t.Text).Where(t => !string.IsNullOrWhiteSpace(t)).ToList() : new List<string>();
                string aumid = null, app = null;
                try { aumid = n.AppInfo.AppUserModelId; } catch { }
                try { app = n.AppInfo.DisplayInfo.DisplayName; } catch { } // (fails for some removed or unpackaged apps)
                if (string.IsNullOrEmpty(app)) app = aumid != null ? aumid.Split('!')[0].Split('\\').Last() : "Notification";
                return new Note
                {
                    Id = n.Id,
                    App = app,
                    Aumid = aumid,
                    Title = texts.Count > 0 ? texts[0] : app,
                    Body = string.Join("\n", texts.Skip(1)),
                    When = n.CreationTime.LocalDateTime,
                };
            }
            catch { return null; }
        }

        public static void Remove(Note x) { RemoveAll(new[] { x }); }

        // Several at once (one app's "Clear"): one change message at the end, not one per notification
        public static void RemoveAll(IEnumerable<Note> notes)
        {
            foreach (Note x in notes.ToList())
            {
                try { listener.RemoveNotification(x.Id); } catch (Exception e) { Log.Write(e); }
                Current.Remove(x);
            }
            Tell();
        }

        public static void ClearAll()
        {
            try { listener.ClearNotifications(); } catch (Exception e) { Log.Write(e); }
            Current.Clear();
            Tell();
        }

        // Opens the app the notification came from
        // Opens what the notification points at (the chat, the page), as Windows' own list does; else the app (Toasts.cs)
        public static void Open(Note x) { Toasts.Open(x); }

        // Windows' own banners per app (Settings > Notifications > an app > Show notification banners). Glass
        // remembers which ones it turned off and only turns those back on.
        // Known limit: Windows stores "off" the same way whether Glass or you set it, so a banner switch you change in
        // Windows Settings while Glass runs is reset when Glass quits (while Glass runs those switches do nothing anyway).
        static void WindowsBanners(bool on, IEnumerable<string> apps = null)
        {
            try
            {
                string before = Settings.Get("banners_off", "");
                var mine = new HashSet<string>(before.Split('|').Where(s => s.Length > 0), StringComparer.OrdinalIgnoreCase);
                using (RegistryKey root = Registry.CurrentUser.OpenSubKey(SettingsKey, true))
                {
                    if (root == null) return;
                    if (on)
                    {
                        foreach (string app in mine) BannerBack(root, app);
                        if (mine.Count > 0) Settings.TrySetPersisted("banners_off", "");
                        return;
                    }

                    // Windows' own prompts (Bluetooth pairing, Swift Pair, Windows Hello, updates) keep their banners: they
                    // have buttons a Glass banner can't press. Ones switched off by older builds are switched back on once.
                    var system = mine.Where(SystemToast).ToList();
                    foreach (string app in system) { BannerBack(root, app); mine.Remove(app); }
                    if (system.Count > 0) Settings.TrySetPersisted("banners_off", string.Join("|", mine));
                    var eligible = new List<string>();
                    foreach (string app in apps ?? root.GetSubKeyNames())
                    using (RegistryKey key = root.OpenSubKey(app))
                        if (key != null && key.GetValue("ShowBanner") == null && !SystemToast(app)) eligible.Add(app);
                    if (eligible.Count == 0) return;
                    int priorCount = mine.Count;
                    mine.UnionWith(eligible);
                    if (mine.Count != priorCount && !Settings.TrySetPersisted("banners_off", string.Join("|", mine))) return;
                    foreach (string app in eligible) BannerOff(root, app);
                }
            }
            catch (Exception e) { Log.Write(e); }
        }

        // Windows' own prompts, whose buttons only Windows can press: they keep Windows' banners and get no Glass banner
        static bool SystemToast(string aumid)
        {
            return aumid != null && (aumid.StartsWith("Windows.SystemToast.", StringComparison.OrdinalIgnoreCase) ||
                aumid.StartsWith("Microsoft.WindowsAlarms_", StringComparison.OrdinalIgnoreCase)); // (Clock: alarms and timers, whose Snooze only Windows can press)
        }

        // Turns one app's Windows banners off; false if it was already off (then it's the user's choice, not ours)
        static bool BannerOff(RegistryKey root, string app)
        {
            using (RegistryKey k = root.OpenSubKey(app, true))
            {
                if (k == null || k.GetValue("ShowBanner") != null) return false;
                k.SetValue("ShowBanner", 0, RegistryValueKind.DWord);
                return true;
            }
        }

        static void BannerBack(RegistryKey root, string app)
        {
            using (RegistryKey k = root.OpenSubKey(app, true))
                if (k != null && Equals(k.GetValue("ShowBanner"), 0)) k.DeleteValue("ShowBanner", false);
        }

        // --shot self-check on a throwaway entry (never a real app): off, "already off" isn't taken over, back on
        public static string BannerCheck()
        {
            const string test = "Glass.SelfTest";
            try
            {
                using (RegistryKey root = Registry.CurrentUser.OpenSubKey(SettingsKey, true))
                {
                    if (root == null) return "SKIP banner switch check: no notification settings";
                    root.CreateSubKey(test).Dispose();
                    try
                    {
                        bool off = BannerOff(root, test), second = BannerOff(root, test);
                        object value;
                        using (RegistryKey k = root.OpenSubKey(test)) value = k.GetValue("ShowBanner");
                        BannerBack(root, test);
                        object after;
                        using (RegistryKey k = root.OpenSubKey(test)) after = k.GetValue("ShowBanner");
                        using (RegistryKey k = root.OpenSubKey(test, true)) k.SetValue("ShowBanner", 1, RegistryValueKind.DWord);
                        BannerBack(root, test);
                        object enabled;
                        using (RegistryKey k = root.OpenSubKey(test)) enabled = k.GetValue("ShowBanner");
                        bool ok = off && !second && Equals(value, 0) && after == null && Equals(enabled, 1);
                        return (ok ? "PASS" : "FAIL") + " banner switch check: restore only Glass-owned disabled banners";
                    }
                    finally { root.DeleteSubKeyTree(test, false); }
                }
            }
            catch (Exception e) { return "FAIL banner switch check: " + e.Message; }
        }

        // --shot: a sample banner
        public static void Sample()
        {
            Banner.Pop(new Note { App = "Glass", Title = "Notifications look like this", Body = "They slide in at the top right and go away after a few seconds.", When = DateTime.Now });
        }

        // ---- the clock's menu: Notification Center

        // Grouped by app like macOS, under "Today" and "Earlier": one app's several notifications are a deck (the newest
        // card, two thin slivers under it, "3 more from Mail"); a click fans the deck out in place (the cards slide out of
        // it one after another) under a header with "Show less" and x (clears that app's). Each card's x dismisses just it.
        // Only ~30 cards are built at first (lists of 200+ opened slowly); "Show more" builds the next ones.
        const int Page = 30;
        static object centerFor; // the open menu the state below belongs to (forgotten when another one opens)
        static readonly Dictionary<string, int> opened = new Dictionary<string, int>(); // open decks: deck -> cards shown
        static int budget;

        static string GroupKey(Note x) { return x.Aumid ?? x.App; }
        static bool Today(Note x) { return x.When.Date == DateTime.Today; }
        static string PauseKey(Note x)
        {
            using (var hash = System.Security.Cryptography.SHA256.Create())
                return "notify_pause_" + BitConverter.ToString(hash.ComputeHash(System.Text.Encoding.UTF8.GetBytes(GroupKey(x) ?? ""))).Replace("-", "");
        }

        static DateTime ActivePause(string stored, DateTime now)
        {
            long ticks;
            return long.TryParse(stored, out ticks) && ticks > now.Ticks && ticks <= DateTime.MaxValue.Ticks
                ? new DateTime(ticks, DateTimeKind.Utc) : DateTime.MinValue;
        }

        static DateTime PausedUntil(Note x, DateTime now)
        {
            return ActivePause(Settings.Get(PauseKey(x), ""), now);
        }
        internal static bool IsPaused(Note x) { return PausedUntil(x, DateTime.UtcNow) != DateTime.MinValue; }

        static DateTime PauseEnd(DateTime now, int minutes)
        {
            return minutes == 0 ? now.Date.AddDays(1).AddHours(8) : now.AddMinutes(minutes);
        }

        internal static string PauseCheck()
        {
            var note = new Note { Aumid = "Glass.Pause.Check" };
            var other = new Note { Aumid = "Glass.Pause.Other" };
            var now = new DateTime(2026, 12, 13, 19, 0, 0);
            var until = PauseEnd(now, 30).ToUniversalTime();
            string stored = until.Ticks.ToString();
            bool ok = PauseKey(note) != PauseKey(other) &&
                ActivePause(stored, until.AddSeconds(-1)) == until &&
                ActivePause(stored, until) == DateTime.MinValue &&
                ActivePause("9223372036854775807", until) == DateTime.MinValue &&
                PauseEnd(now, 0) == now.Date.AddDays(1).AddHours(8);
            return (ok ? "PASS" : "FAIL") + " notification pause: per-app delivery and expiry";
        }

        static FrameworkElement PauseOptions(Note note, Action update)
        {
            var choices = new WrapPanel { Margin = new Thickness(12, 3, 12, 5) };
            DateTime end = PausedUntil(note, DateTime.UtcNow);
            string key = PauseKey(note);
            if (end != DateTime.MinValue)
            {
                var text = end.ToLocalTime();
                string label = text.Date == DateTime.Today ? text.ToString("t") : text.ToString("ddd t");
                choices.Children.Add(Chip(null, "Paused until " + label + " · Resume", true, () =>
                {
                    Settings.Clear(key);
                    update();
                }));
                return choices;
            }
            var more = Chip(null, "Pause banners…", false, () =>
            {
                choices.Children.Clear();
                foreach (var item in new[] { Tuple.Create("30 min", 30), Tuple.Create("1 hour", 60), Tuple.Create("Until tomorrow", 0) })
                {
                    var choice = item;
                    choices.Children.Add(Chip(null, choice.Item1, false, () =>
                    {
                        Settings.Set(key, PauseEnd(DateTime.Now, choice.Item2).ToUniversalTime().Ticks.ToString());
                        Banner.HideApp(GroupKey(note));
                        update();
                    }));
                }
                choices.Children.Add(Chip(null, "Cancel", false, update));
            });
            choices.Children.Add(more);
            return choices;
        }

        static string DeckKey(Note x) { return GroupKey(x) + (Today(x) ? "|today" : "|earlier"); } // (an app can have a deck in both)

        // Per app and day bucket (Today first), the deck with the newest notification first, newest first inside each
        public static List<List<Note>> Groups(IEnumerable<Note> notes)
        {
            return notes.OrderByDescending(x => x.When).GroupBy(DeckKey).Select(g => g.ToList()).ToList();
        }

        // How many groups from start fit in budget cards (a closed deck is one card); at least one
        static int Fitting(List<List<Note>> groups, int start, int budget, Func<List<Note>, int> cards)
        {
            int n = 0;
            for (int i = start; i < groups.Count && (n == 0 || budget > 0); i++, n++) budget -= cards(groups[i]);
            return n;
        }

        static int Cards(List<Note> g)
        {
            int shown;
            return g.Count > 1 && opened.TryGetValue(DeckKey(g[0]), out shown) ? Math.Min(g.Count, shown) : 1;
        }

        internal static long BuildMs; // (perf check: how long the last fill took)
        public static void Center(Dropdown d)
        {
            if (CatchUpCount > 0)
            {
                foreach (Note note in Current) note.CatchUpUnread = false;
                CatchUpCount = 0;
                Tell();
            }
            var t = System.Diagnostics.Stopwatch.StartNew();
            Center(d, d.Body, d.Rebuild, d.Fit);
            BuildMs = t.ElapsedMilliseconds;
            if (hookedCenter == d) return; // (once per opening: Closed forgets its handlers when it fires)
            hookedCenter = d;
            d.Closed += (s, e) =>
            {
                if (hookedCenter == d) hookedCenter = null;
                if (centerFor == d) { centerBody = null; centerFor = null; } // (closed or hidden warm: let go of its rows; a newer panel's are kept)
            };
        }
        static Dropdown hookedCenter;

        // (the panel, refill and resize apart from Dropdown so a test can render it off-screen)
        public static void Center(object menu, Panel body, Action refill, Action fit)
        {
            if (centerFor != menu) { centerFor = menu; opened.Clear(); budget = Page; }
            centerBody = body;
            Action rebuild = () => { var before = Places(); refill(); Glide(before); }; // (FLIP: rows slide from where they were)
            var chips = new StackPanel { Orientation = Orientation.Horizontal };
            chips.Children.Add(Chip("\uE708", "Focus", Dnd, () => { Focus.Mode = Dnd ? "" : "dnd"; rebuild(); })); // Do Not Disturb (through Focus: any Focus timer is cleared)
            var list = new StackPanel();
            if (Current.Count > 0) chips.Children.Add(Chip(null, "Clear all", false, () => Out(list, ClearAll, rebuild)));
            body.Children.Add(Keyed(Dropdown.Header("Notifications", chips), "head"));
            if (Current.Count == 0) body.Children.Add(Keyed(Dropdown.Info("No notifications"), "empty"));
            string held = Focus.Held();
            if (held != null) body.Children.Add(Keyed(Dropdown.Info("Banners paused: " + held), "held"));
            if (later.Count > 0)
            {
                var saved = Current.Where(note => later.ContainsKey(ReminderId(note))).OrderBy(note => Math.Abs(later[ReminderId(note)])).ToList();
                if (saved.Count > 0) body.Children.Add(Dropdown.Section("Later"));
                foreach (Note note in saved)
                {
                    long due = later[ReminderId(note)];
                    string label = due < 0 ? "Ready" : new DateTime(due, DateTimeKind.Utc).ToLocalTime().ToString("g");
                    body.Children.Add(Dropdown.Row(null, note.App, label, false, () => { Dropdown.CloseAll(); Open(note); }));
                }
            }
            var gameGroups = Groups(Current.Where(note => note.DuringGame));
            if (gameGroups.Count > 0)
            {
                body.Children.Add(Keyed(Dropdown.Section("While you were playing"), "game"));
                foreach (List<Note> game in gameGroups.Take(Page)) body.Children.Add(Group(game, rebuild, fit, "game:"));
            }
            var groups = Groups(Current.Where(note => !note.DuringGame).Concat(gameGroups.Skip(Page).SelectMany(game => game)));
            body.Children.Add(list);
            Action<int> page = null;
            page = start =>
            {
                int n = Fitting(groups, start, start == 0 ? budget : Page, Cards);
                for (int i = start; i < start + n; i++)
                {
                    bool today = Today(groups[i][0]);
                    if (i == 0 || today != Today(groups[i - 1][0])) list.Children.Add(Keyed(Dropdown.Section(today ? "Today" : "Earlier"), today ? "today" : "earlier"));
                    list.Children.Add(Group(groups[i], rebuild, fit));
                }
                int rest = groups.Skip(start + n).Sum(g => g.Count);
                if (rest == 0) return;
                Border more = null;
                more = Dropdown.Row(null, "Show more", rest + " more", false, () => { var before = Places(); list.Children.Remove(more); budget += Page; page(start + n); Relayout(); fit(); Glide(before); });
                list.Children.Add(Keyed(more, "more"));
            };
            if (groups.Count > 0) page(0);
            body.Children.Add(Keyed(Dropdown.Line(), "line"));
            body.Children.Add(Keyed(Dropdown.Link("Notification Settings\u2026", "ms-settings:notifications"), "link"));
        }

        // ---- FLIP for the panel's rows (decks, section titles, the bottom links), keyed by their Tag: the change is laid out
        // once, then each row slides from where it was to its new place with a transform (no layout per frame), new rows fade
        // in, a deck that grew is revealed by a clip. Same spring and length as the glass's own height change.
        static Panel centerBody;

        static T Keyed<T>(T e, object key) where T : FrameworkElement { e.Tag = key; return e; }

        static IEnumerable<FrameworkElement> Rows()
        {
            if (centerBody == null) yield break;
            foreach (UIElement c in centerBody.Children)
            {
                var f = c as FrameworkElement;
                if (f == null) continue;
                if (f.Tag != null) { yield return f; continue; }
                var list = f as Panel;
                if (list != null) foreach (UIElement r in list.Children) { var g = r as FrameworkElement; if (g != null && g.Tag != null) yield return g; }
            }
        }

        static Dictionary<object, Point> Places() { return Flip.Places(centerBody, Rows()); }

        static int FlipMs { get { return Motion.Ms("menus", 420); } }

        // The change laid out before the menu reads its height: WPF re-measures a changed deck only, not the panel around
        // it, until its next layout pass, so the glass kept the old height (the empty space under a folded deck)
        static void Relayout() { if (centerBody != null) centerBody.UpdateLayout(); }

        static void Glide(Dictionary<object, Point> before)
        {
            if (centerBody == null || before.Count == 0 || !Motion.On("nc_open")) return;
            Flip.Glide(centerBody, Rows(), before, FlipMs, false);
        }

        // A deck that grew: a clip opens from its old height to the new one while the rows under it slide down
        static void Reveal(FrameworkElement box, double from)
        {
            double to = box.ActualHeight, w = box.ActualWidth;
            if (to <= from + 0.5 || !Motion.On("nc_open")) return;
            int ms = FlipMs;
            var clip = new RectangleGeometry(new Rect(-12, 0, w + 24, from)); // (wider: the cards' x sits outside them)
            box.Clip = clip;
            var a = new RectAnimation(new Rect(-12, 0, w + 24, from), new Rect(-12, 0, w + 24, to), TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Smooth(ms) };
            a.Completed += (s, e) => { if (box.Clip == clip) box.Clip = null; };
            Flip.SecondTick(() => clip.BeginAnimation(RectangleGeometry.RectProperty, a));
        }

        // Going away (one card, an app's deck, everything): slides right and fades, then `remove` (the data) and `rebuild`
        // (the FLIP), the rebuild only if the panel is still on screen (Esc right after a x: the menu is gone or hidden)
        static void Out(UIElement e, Action remove, Action rebuild)
        {
            Action then = () => { remove(); if (PresentationSource.FromVisual(e) != null) rebuild(); };
            if (!Motion.On("nc_open")) { then(); return; }
            int ms = Motion.Ms("nc_open", 180);
            var move = new TranslateTransform();
            e.RenderTransform = move;
            e.IsHitTestVisible = false;
            var a = new DoubleAnimation(0, 48, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate };
            a.Completed += (s, x) => { try { then(); } catch (Exception ex) { Log.Write(ex); } };
            move.BeginAnimation(TranslateTransform.XProperty, a);
            e.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(ms)) { EasingFunction = Motion.Accelerate });
        }

        // One app's deck. Opening/closing it refills only its own panel (no full rebuild, the scroll stays)
        static FrameworkElement Group(List<Note> g, Action rebuild, Action fit, string prefix = "")
        {
            string key = prefix + DeckKey(g[0]);
            var box = Keyed(new StackPanel { Background = Brushes.Transparent }, key);
            Border hoverClear = null; // a closed deck's x (clears the app's), shown while the mouse is on the deck
            box.MouseEnter += (s, e) => { if (hoverClear != null) hoverClear.Opacity = 1; };
            box.MouseLeave += (s, e) => { if (hoverClear != null) hoverClear.Opacity = 0; };
            Action clear = () => Out(box, () => RemoveAll(g), rebuild);
            Action fill = null;
            Action<int> apply = shown =>
            {
                var before = Places();
                double was = box.ActualHeight;
                int had; // cards already out ("Show more" staggers only the new ones)
                if (!opened.TryGetValue(key, out had)) had = 0;
                if (shown > 0) opened[key] = shown; else opened.Remove(key);
                fill();
                Relayout();
                fit();
                Glide(before);
                Reveal(box, was);
                // Fanning out: the cards slide out of the deck one after another (Settings > Animations > Notification Center)
                if (shown > 0 && Motion.Rich("nc_open")) Motion.Stagger(box.Children.Cast<UIElement>().Skip(1 + had), "nc_open", -16, 300, 45, 0);
            };
            // Closing: the fanned cards fold up and fade first, then the deck re-forms and the rows under it slide up
            Action<int> show = shown =>
            {
                if (shown > 0 || !Motion.On("nc_open") || box.Children.Count < 2) { apply(shown); return; }
                int ms = Motion.Ms("nc_open", 160), k = 0;
                DoubleAnimation last = null;
                foreach (UIElement c in box.Children.Cast<UIElement>().Skip(1).Reverse())
                {
                    var move = new TranslateTransform();
                    c.RenderTransform = move;
                    last = new DoubleAnimation(0, -12, TimeSpan.FromMilliseconds(ms)) { BeginTime = TimeSpan.FromMilliseconds(Math.Min(k++, 6) * 20), EasingFunction = Motion.Accelerate };
                    move.BeginAnimation(TranslateTransform.YProperty, last);
                    c.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(ms)) { BeginTime = last.BeginTime, EasingFunction = Motion.Accelerate });
                }
                box.IsHitTestVisible = false;
                var done = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms + Math.Min(k - 1, 6) * 20) };
                done.Tick += (s, e) => { done.Stop(); if (PresentationSource.FromVisual(box) == null) return; box.IsHitTestVisible = true; apply(0); }; // (the menu closed meanwhile: a new deck owns opened[key])
                done.Start();
            };
            fill = () =>
            {
                box.Children.Clear();
                box.Margin = new Thickness(0);
                hoverClear = null;
                int shown;
                Func<Note, Action> dismiss = n => () => { Border c = null; c = box.Children.OfType<Border>().FirstOrDefault(x => x.Tag == n); Out(c ?? (UIElement)box, () => Remove(n), rebuild); };
                var pause = PauseOptions(g[0], () => { fill(); Relayout(); fit(); });
                if (g.Count == 1) { box.Children.Add(CenterCard(g[0], null, dismiss(g[0]))); box.Children.Add(pause); return; }
                if (!opened.TryGetValue(key, out shown))
                {
                    // Closed deck: a click anywhere on it fans it out; the card's x dismisses the top one, the small x the app's
                    var card = CenterCard(g[0], () => show(Page), dismiss(g[0]));
                    card.Margin = new Thickness(4, 2, 4, 0);
                    box.Children.Add(card);
                    for (int i = 1; i <= Math.Min(2, g.Count - 1); i++)
                    {
                        var layer = Banner.StackLayer(i, 4);
                        layer.Height = 6; // (thinner glass slivers than the banner's)
                        layer.Background = Theme.Fill; // (the banner's dark plates looked like holes on the menu's glass)
                        box.Children.Add(layer);
                    }
                    var foot = new DockPanel { Margin = new Thickness(14, 3, 8, 4), Background = Brushes.Transparent, Cursor = Cursors.Hand };
                    var x = Close(18, "Clear " + g[0].App, clear);
                    x.Opacity = 0;
                    DockPanel.SetDock(x, System.Windows.Controls.Dock.Right);
                    foot.Children.Add(x);
                    foot.Children.Add(Dropdown.Text((g.Count - 1) + " more from " + g[0].App, 11.5, Theme.Secondary, false));
                    foot.MouseLeftButtonUp += (s, e) => show(Page);
                    box.Children.Add(foot);
                    hoverClear = x;
                    box.Children.Add(pause);
                    return;
                }
                // Fanned out: header (app icon and name, "Show less", x), then its cards, a gap before the next app
                box.Margin = new Thickness(0, 0, 0, 8);
                var head = new DockPanel { Margin = new Thickness(10, 6, 6, 4), Background = Brushes.Transparent, Cursor = Cursors.Hand };
                var buttons = new StackPanel { Orientation = Orientation.Horizontal };
                buttons.Children.Add(Chip(null, "Show less", false, () => show(0)));
                buttons.Children.Add(Close(22, "Clear", clear));
                DockPanel.SetDock(buttons, System.Windows.Controls.Dock.Right);
                head.Children.Add(buttons);
                var icon = new Image { Source = Banner.AppIcon(g[0]), Width = 18, Height = 18, Margin = new Thickness(0, 0, 8, 0) };
                RenderOptions.SetBitmapScalingMode(icon, BitmapScalingMode.HighQuality);
                DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
                head.Children.Add(icon);
                head.Children.Add(Dropdown.Text(g[0].App, 13, Theme.Primary, true));
                head.MouseLeftButtonUp += (s, e) => show(0);
                box.Children.Add(head);
                foreach (Note n in g.Take(shown)) box.Children.Add(CenterCard(n, null, dismiss(n)));
                if (g.Count > shown) box.Children.Add(Dropdown.Row(null, "Show more", (g.Count - shown) + " more", false, () => apply(shown + Page)));
                box.Children.Add(pause);
            };
            fill();
            return box;
        }

        // A notification card on the menu's glass (open = null: opens the app)
        static Border CenterCard(Note x, Action open, Action close)
        {
            var card = Banner.Card(x, open ?? (() => { Dropdown.CloseAll(); Open(x); }), close);
            card.Margin = new Thickness(4, 2, 4, 4);
            card.Tag = x; // (its x slides this card out: see Group)
            card.Background = Theme.Fill;
            var menu = new ContextMenu();
            card.ContextMenu = menu;
            menu.Opened += (s, e) =>
            {
                menu.Items.Clear();
                long due;
                bool scheduled = later.TryGetValue(ReminderId(x), out due);
                var reminder = new MenuItem { Header = scheduled ? "Change reminder" : "Remind me", IsEnabled = scheduled || later.Count < 16 };
                foreach (var option in new[] { new { Label = "In 30 minutes", When = DateTime.Now.AddMinutes(30) }, new { Label = "Tomorrow at 9 AM", When = DateTime.Today.AddDays(1).AddHours(9) } })
                {
                    var item = new MenuItem { Header = option.Label };
                    item.Click += (sender, args) => Remind(x, option.When);
                    reminder.Items.Add(item);
                }
                menu.Items.Add(reminder);
                if (scheduled)
                {
                    var cancel = new MenuItem { Header = "Remove reminder" };
                    cancel.Click += (sender, args) => Remind(x, null);
                    menu.Items.Add(cancel);
                }
                menu.Items.Add(new Separator());
                menu.Items.Add(new MenuItem { Header = "Windows created it at " + x.When.ToString("T"), IsEnabled = false });
                if (x.Received != default(DateTime))
                    menu.Items.Add(new MenuItem { Header = "Glass received it at " + x.Received.ToString("T"), IsEnabled = false });
                if (x.Delivery != null) menu.Items.Add(new MenuItem { Header = x.Delivery, IsEnabled = false });
            };
            return card;
        }

        // A small rounded chip ("Focus", "Clear all", "Show less"); lit: switched on (Focus while Do Not Disturb is on)
        static Border Chip(string glyph, string text, bool lit, Action click)
        {
            Brush ink = lit ? Theme.OnInk : Theme.Primary;
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            if (glyph != null) { var gl = Dropdown.Glyph(glyph, 10.5, ink); gl.Margin = new Thickness(0, 1, 5, 0); row.Children.Add(gl); }
            row.Children.Add(Dropdown.Text(text, 11.5, ink, lit));
            var b = new Border { CornerRadius = new CornerRadius(11), Padding = new Thickness(9, 2, 9, 3), Margin = new Thickness(6, 0, 0, 0), Child = row, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
            if (lit) b.Background = Theme.OnFill; else Theme.Hover(b, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; try { click(); } catch (Exception ex) { Log.Write(ex); } };
            return b;
        }

        // A round x button (a deck's "clear this app")
        static Border Close(double size, string tip, Action click)
        {
            var b = Theme.Hover(new Border { Width = size, Height = size, CornerRadius = new CornerRadius(size / 2), Margin = new Thickness(6, 0, 0, 0), Child = Dropdown.Glyph("\uE711", size * 0.4, Theme.Primary), Cursor = Cursors.Hand, ToolTip = tip, VerticalAlignment = VerticalAlignment.Center }, Theme.Fill);
            b.MouseLeftButtonUp += (s, e) => { e.Handled = true; click(); };
            return b;
        }

        // Self-check of the grouping and the first page (no Windows, no UI)
        public static string GroupCheck()
        {
            DateTime t = new DateTime(2026, 1, 1, 12, 0, 0);
            Func<string, string, int, Note> note = (app, aumid, min) => new Note { App = app, Aumid = aumid, Title = app + min, When = t.AddMinutes(min) };
            Note a1 = note("Mail", "mail!App", 1), b2 = note("Teams", null, 2), a3 = note("Mail", "mail!App", 3), c4 = note("Chat", "chat!App", 4), m5 = note("Mail", "other!App", 5);
            var groups = Groups(new[] { a1, b2, a3, c4, m5 });
            bool order = groups.Count == 4 && groups[0].SequenceEqual(new[] { m5 }) && groups[1].SequenceEqual(new[] { c4 }) &&
                groups[2].SequenceEqual(new[] { a3, a1 }) && groups[3].SequenceEqual(new[] { b2 }); // same name, different app: apart
            var many = Enumerable.Range(0, 220).Select(i => note("App" + (i % 40), "app" + (i % 40), -i)).ToList();
            var big = Groups(many);
            Func<List<Note>, int> closed = g => 1, open = g => g.Count;
            bool paging = big.Count == 40 && big.All(g => g.Count >= 5) && big[0][0] == many[0] &&
                Fitting(big, 0, Page, closed) == 30 && Fitting(big, 30, Page, closed) == 10 &&
                Fitting(big, 0, 3, open) == 1 && Fitting(big, 0, 0, closed) == 1 && Fitting(big, 40, Page, closed) == 0;
            DateTime now = DateTime.Now;
            Note t1 = new Note { App = "Mail", Aumid = "mail!App", When = now }, t2 = new Note { App = "Mail", Aumid = "mail!App", When = now.AddSeconds(-1) }, y1 = new Note { App = "Mail", Aumid = "mail!App", When = now.AddDays(-1) };
            var days = Groups(new[] { y1, t2, t1 });
            bool split = days.Count == 2 && days[0].SequenceEqual(new[] { t1, t2 }) && days[1].SequenceEqual(new[] { y1 }) && Today(days[0][0]) && !Today(days[1][0]); // Today's deck, then Earlier's
            return (order && paging && split ? "PASS" : "FAIL") + " notification groups: per app newest first, Today / Earlier decks, ~30 cards per page";
        }
    }

    // A notification banner: glass card at the top right, app icon, app name, title, two lines of text.
    // Slides in, stays 6 s (longer while the mouse is on it), click opens the app, the x closes it.
    public class Banner : GlassWindow
    {
        static readonly List<Banner> shown = new List<Banner>();
        const double Width0 = 356;
        readonly DispatcherTimer life = new DispatcherTimer { Interval = TimeSpan.FromSeconds(6) };
        bool closing, centred; // centred: iPhone style, out of the island

        static Banner()
        {
            Events.Raised += (ev, h) => { if (ev == Native.EVENT_SYSTEM_FOREGROUND) CloseForGame(); };
        }

        static void CloseForGame()
        {
            if (shown.Count == 0 || Glass.Focus.GameHold() == null) return;
            foreach (Banner banner in shown.ToArray())
            {
                banner.closing = true;
                banner.life.Stop();
                shown.Remove(banner);
                banner.Close();
            }
        }

        public static void Pop(Note x)
        {
            if (Glass.Focus.GameHold() != null || Notify.IsPaused(x)) return;
            Banner same = shown.Find(y => !y.closing && y.from == (x.Aumid ?? x.App));
            if (same != null && !same.typing) { shown.Remove(same); shown.Add(same); same.Add(x); return; }
            Banner oldest;
            while (shown.Count >= 3 && (oldest = shown.Find(y => !y.typing)) != null) oldest.Dismiss();
            var b = new Banner(x);
            shown.Add(b);
            b.Show();
            Restack();
            if (b.centred && NowBar.Current != null) NowBar.Current.Nudge(); // (it drops out of the island)
        }

        internal static void HideApp(string app)
        {
            foreach (Banner banner in shown.ToArray())
                if (banner.from == app && !banner.typing) banner.Dismiss();
        }

        // Sticky banners (calls, alarms) whose notification Windows no longer lists
        internal static void Gone(Dictionary<uint, Note> still)
        {
            foreach (Banner b in shown.ToArray())
                if (!b.typing && b.info != null && b.info.Sticky && b.latest.Id != 0 && !still.ContainsKey(b.latest.Id)
                    && !still.Values.Any(n => (n.Aumid ?? n.App) == b.from && n.Title == b.latest.Title)) b.Dismiss(); // (re-posted under a new ID: still ringing)
        }

        static void Restack()
        {
            double y = (MenuBar.Current != null ? MenuBar.BarHeight : 0) + 8;
            for (int i = shown.Count - 1; i >= 0; i--) // newest on top
            {
                Banner b = shown[i];
                if (b.Top != y - Shadow)
                {
                    b.Top = y - Shadow;
                    b.BackdropFill = Theme.Bar;
                    b.QueueBackdrop();
                }
                y += b.Height - 2 * Shadow + 8;
            }
        }

        readonly string from; // the app (stacks are per app)
        int count = 1;
        Note latest;
        ToastInfo info; // the latest one's click target and buttons (null: unreadable)
        readonly StackPanel pile = new StackPanel(); // the card, then the thin layers of a stack peeking out below it
        static readonly Brush Layer = Freeze(new SolidColorBrush(Color.FromArgb(215, 78, 78, 88))), LayerRim = Freeze(new SolidColorBrush(Color.FromArgb(110, 255, 255, 255)));
        static readonly Brush LayerLight = Freeze(new SolidColorBrush(Color.FromArgb(215, 222, 222, 228))), LayerRimLight = Freeze(new SolidColorBrush(Color.FromArgb(40, 0, 0, 0))); // (the dark layers looked like a shadow under light cards)
        static Brush Freeze(Brush b) { b.Freeze(); return b; }

        Banner(Note x, string job = null, string glyph = null)
        {
            jobKey = job;
            jobGlyph = glyph;
            from = job != null ? "job:" + job : x.Aumid ?? x.App;
            latest = x;
            info = job != null ? null : Toasts.Read(x.Id);
            KeepUp();
            CustomShape = true; // the glass covers the card only; the stack's layers below are plain see-through plates
            NoActivate = true;
            ShowActivated = false;
            Topmost = true;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            Radius = 18;
            BackdropFill = Theme.Bar;
            GlassWidth = Width0;
            Root.Children.Add(pile);
            Build();
            // iPhone style: under the island in the middle, growing down out of it; else the top right
            centred = Theme.IPhone && (NowBar.Current == null || !NowBar.Current.CardOpen); // (not over the island's open card)
            Left = centred ? (SystemParameters.PrimaryScreenWidth - Width0) / 2 - Shadow : SystemParameters.PrimaryScreenWidth - 10 - Width0 - Shadow;
            Top = (MenuBar.Current != null ? MenuBar.BarHeight : 0) + 8 - Shadow;
            life.Tick += (s, e) => { if (!typing && !jobRunning && (!IsMouseOver || Glass.Focus.GameHold() != null)) Dismiss(); };
            MotionArea = "banner";
            Loaded += (s, e) => { PlaceCard(); if (Motion.Rich("banner")) SlideIn(-56); else if (centred) DropIn(); else SpringIn(0.9); life.Start(); };
            Swipe();
        }

        // Swipe it away: drag sideways (to the right; leftwards only gives a little) and let go past 90 px.
        // A press that doesn't move stays a click (opens the app)
        void Swipe()
        {
            POINT down = new POINT();
            double startLeft = 0, lastDx = 0, speed = 0; // speed: px/ms over the last move (a flick)
            long lastAt = 0;
            bool pressed = false, dragging = false;
            PreviewMouseLeftButtonDown += (s, e) => { if (typing) return; Native.GetCursorPos(out down); startLeft = Left; pressed = true; dragging = false; }; // (typing: a drag selects text)
            PreviewMouseMove += (s, e) =>
            {
                if (!pressed || closing || e.LeftButton != MouseButtonState.Pressed) return;
                POINT p; Native.GetCursorPos(out p);
                double dx = (p.X - down.X) / Dpi;
                if (!dragging && Math.Abs(dx) < 6) return;
                if (!dragging) { dragging = true; speed = 0; lastDx = dx; lastAt = Environment.TickCount; CaptureMouse(); life.Stop(); BeginAnimation(LeftProperty, null); BeginAnimation(OpacityProperty, null); }
                long now = Environment.TickCount;
                if (now > lastAt) { speed = 0.6 * speed + 0.4 * (dx - lastDx) / (now - lastAt); lastAt = now; lastDx = dx; }
                Left = startLeft + (dx > 0 ? dx : dx * 0.25);
                Opacity = Math.Max(0.15, 1 - Math.Max(0, dx) / 260);
            };
            PreviewMouseLeftButtonUp += (s, e) =>
            {
                pressed = false;
                if (!dragging) return;
                dragging = false; // (before releasing: LostMouseCapture must not snap back a real swipe)
                ReleaseMouseCapture();
                e.Handled = true; // (not a click)
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                if (Environment.TickCount - lastAt > 80) speed = 0; // (held still before letting go: not a flick)
                if (Left - startLeft > 90 || speed > 0.5)
                {
                    closing = true;
                    shown.Remove(this);
                    double rest = SystemParameters.PrimaryScreenWidth + 10 - Left; // flung: it keeps the hand's speed, then eases out
                    var away = new DoubleAnimation(SystemParameters.PrimaryScreenWidth + 10, Motion.T("banner", Math.Max(120, Math.Min(260, 1.6 * rest / Math.Max(1, speed))))) { EasingFunction = ease };
                    away.Completed += (s2, e2) => { Close(); Restack(); };
                    BeginAnimation(LeftProperty, away);
                    BeginAnimation(OpacityProperty, new DoubleAnimation(0, Motion.T("banner", 180)));
                    return;
                }
                SnapBack(startLeft);
            };
            LostMouseCapture += (s, e) => { if (!dragging) return; dragging = pressed = false; SnapBack(startLeft); };
        }

        void SnapBack(double to)
        {
            var back = new DoubleAnimation(to, Motion.T("banner", 260)) { EasingFunction = new Spring() };
            back.Completed += (s2, e2) => { BeginAnimation(LeftProperty, null); Left = to; };
            BeginAnimation(LeftProperty, back);
            BeginAnimation(OpacityProperty, new DoubleAnimation(1, Motion.T("banner", 200)));
            life.Start();
        }

        double cardHeight;

        // The newest notification's card on top; behind it, one or two thin layers when it's a stack
        void Build()
        {
            Note x = latest;
            pile.Children.Clear();
            ToastInfo read = info;
            Border card = jobKey != null ? JobCard() : Card(x, () => { Toasts.Open(x, read); Dismiss(); }, Dismiss, count, read, true);
            pile.Children.Add(card);
            card.Measure(new Size(Width0, double.PositiveInfinity));
            cardHeight = card.DesiredSize.Height;
            if (count > 1) pile.Children.Add(MorePlate(count - 1));
            pile.Measure(new Size(Width0, double.PositiveInfinity));
            Root.Height = pile.DesiredSize.Height;
            Height = Root.Height + 2 * Shadow;
        }

        // Under a banner that took in more from its app: "+2 more from this app", a smaller faded plate (it isn't glass: the
        // glass covers the card only)
        static Border MorePlate(int more)
        {
            var label = Dropdown.Text("+" + more + " more from this app", 11.5, Theme.Secondary, false);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            return new Border
            {
                Margin = new Thickness(10, 3, 10, 0), Padding = new Thickness(0, 5, 0, 6), CornerRadius = new CornerRadius(12), Child = label,
                Background = Theme.Light ? LayerLight : Layer, BorderBrush = Theme.Light ? LayerRimLight : LayerRim, BorderThickness = new Thickness(0.5),
                RenderTransform = new ScaleTransform(0.94, 0.94), RenderTransformOrigin = new Point(0.5, 0), Opacity = 0.8
            };
        }

        // The i-th thin layer peeking out under a stack's card (inset: the card's own side margin)
        public static Border StackLayer(int i, double inset)
        {
            return new Border { Height = 7, Margin = new Thickness(inset + 14 * i, 0, inset + 14 * i, 0), CornerRadius = new CornerRadius(0, 0, 10, 10), Background = Theme.Light ? LayerLight : Layer, BorderBrush = Theme.Light ? LayerRimLight : LayerRim, BorderThickness = new Thickness(1, 0, 1, 1), Opacity = 1 - 0.25 * (i - 1) };
        }

        void PlaceCard() { PlaceGlassAt(new Rect(0, 0, Width0, cardHeight), Radius); }

        // Another one from the same app: it becomes the top card, the count goes up, and the banner stays a while longer
        void Add(Note x)
        {
            latest = x;
            info = Toasts.Read(x.Id);
            KeepUp();
            count++;
            Build();
            Dispatcher.BeginInvoke(new Action(PlaceCard), System.Windows.Threading.DispatcherPriority.Loaded);
            life.Stop(); life.Start();
            Restack();
        }

        // ---- Live progress: a download from a browser or FDM, an Explorer copy. One banner per job, updated in place (the bar
        // grows with a transform, no layout); it stays up while the job runs (a swipe sends it away for good), then says
        // "Done" and goes 3 s later. Game launchers' downloads (Steam, Epic, Store) don't pop up: they run for hours.
        static readonly HashSet<string> jobsSeen = new HashSet<string>(); // popped (or swiped away) for this run of the job: cleared when it ends
        readonly string jobKey;
        bool jobRunning;
        ScaleTransform jobBar;
        TextBlock jobName, jobPct;
        readonly string jobGlyph;

        internal static void WatchProgress()
        {
            Downloads.Changed += () =>
            {
                foreach (Downloads.Item d in Downloads.List)
                    if (d.Source == "Browser" || d.Source == "Firefox" || d.Source == "FDM") Job("dl:" + d.Key, d.Name, "\uE896", d.Frac, d.Finished);
                // gone from the list while still running: cancelled (a finished one says Done first, then leaves a few seconds later)
                foreach (Banner b in shown.ToArray())
                    if (b.jobRunning && b.jobKey.StartsWith("dl:") && !Downloads.List.Any(d => "dl:" + d.Key == b.jobKey)) b.Stopped();
                jobsSeen.RemoveWhere(k => k.StartsWith("dl:") && !Downloads.List.Any(d => "dl:" + d.Key == k)); // (a re-download of the same file pops again)
            };
            Copies.Changed += () => Job("copy", Copies.Count > 1 ? "Copying files (" + Copies.Count + ")" : "Copying files", "\uE8C8", Copies.Percent / 100.0, !Copies.Active);
        }

        static void Job(string key, string name, string glyph, double frac, bool done)
        {
            if (done) jobsSeen.Remove(key); // (the next copy, or the same download again, pops its own banner)
            Banner b = shown.Find(y => y.jobKey == key && !y.closing);
            if (b == null)
            {
                if (done || jobsSeen.Contains(key) || Notify.Dnd || Glass.Focus.GameHold() != null) return;
                if (jobsSeen.Count > 200) jobsSeen.Clear();
                jobsSeen.Add(key);
                Banner oldest;
                while (shown.Count >= 3 && (oldest = shown.Find(y => !y.typing)) != null) oldest.Dismiss();
                b = new Banner(new Note { App = "Glass", Title = name, When = DateTime.Now }, key, glyph);
                shown.Add(b);
                b.Show();
                Restack();
            }
            b.Progress(name, frac, done);
        }

        Border JobCard()
        {
            var glyph = Dropdown.Glyph(jobGlyph ?? "\uE896", 16, Brushes.White);
            glyph.HorizontalAlignment = HorizontalAlignment.Center;
            glyph.VerticalAlignment = VerticalAlignment.Center;
            var icon = new Border { Width = 34, Height = 34, CornerRadius = new CornerRadius(8), Background = Theme.Accent, Child = glyph, Margin = new Thickness(0, 0, 12, 0), VerticalAlignment = VerticalAlignment.Center };
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            jobName = Dropdown.Text(latest.Title, 13.5, Theme.Primary, true);
            jobName.TextTrimming = TextTrimming.CharacterEllipsis;
            jobPct = Dropdown.Text("", 11.5, Theme.Secondary, false);
            jobPct.Margin = new Thickness(8, 1, 0, 0);
            DockPanel.SetDock(jobPct, System.Windows.Controls.Dock.Right);
            var head = new DockPanel();
            head.Children.Add(jobPct);
            head.Children.Add(jobName);
            jobBar = new ScaleTransform(0, 1);
            var bar = new Grid { Height = 4, Margin = new Thickness(0, 9, 0, 2) };
            bar.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Theme.Fill });
            bar.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Theme.Accent, RenderTransform = jobBar });
            var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            col.Children.Add(head);
            col.Children.Add(bar);
            var dp = new DockPanel();
            dp.Children.Add(icon);
            dp.Children.Add(col);
            var card = new Border { Padding = new Thickness(14, 12, 14, 12), CornerRadius = new CornerRadius(16), Background = Brushes.Transparent, Child = dp, Cursor = Cursors.Hand };
            card.MouseLeftButtonUp += (s, e) => { if (jobKey.StartsWith("dl:")) Catalog.Open(Stack.Folder); Dismiss(); };
            return card;
        }

        void Progress(string name, double frac, bool done)
        {
            if (jobBar == null || closing) return;
            if (name != null) jobName.Text = name;
            double to = done ? 1 : frac >= 0 ? frac : 0;
            jobPct.Text = done ? "Done" : frac >= 0 ? (int)Math.Round(frac * 100) + "%" : "";
            // the bar grows to the new value (updates come every ~2 s: it glides instead of jumping)
            var grow = new DoubleAnimation(to, TimeSpan.FromMilliseconds(Motion.On("banner") ? 600 : 0)) { EasingFunction = Motion.Decelerate };
            jobBar.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
            jobRunning = !done;
            if (done) { life.Interval = TimeSpan.FromSeconds(3); life.Stop(); life.Start(); }
        }

        // Cancelled: says so, the bar stays where it got to, gone 3 s later
        void Stopped()
        {
            if (jobBar == null || closing) return;
            jobPct.Text = "Stopped";
            jobRunning = false;
            life.Interval = TimeSpan.FromSeconds(3); life.Stop(); life.Start();
        }

        // a call or alarm stays up (a minute at most: a missed call's banner isn't left forever); the rest 6 s
        void KeepUp() { life.Interval = TimeSpan.FromSeconds(info != null && info.Sticky ? 60 : Settings.Num("banner_secs", 6)); } // (Settings > Notifications: 4, 6 or 10 s)

        void Dismiss()
        {
            if (closing) return;
            closing = true;
            life.Stop();
            shown.Remove(this);
            if (Motion.Rich("banner")) SlideOut(-56, () => { Close(); Restack(); });
            else if (centred) LiftOut(() => { Close(); Restack(); }); // (back up into the island)
            else SpringOut(0.95, () => { Close(); Restack(); });
        }

        // The card's reply box: Enter sends it to the app (if the app won't take it, the chat opens with it copied), Esc closes
        static FrameworkElement ReplyBox(Note x, ToastButton send, Action close, bool focus = true)
        {
            var box = new TextBox { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Primary, CaretBrush = Theme.Primary, Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(0, 1, 0, 2), MaxLength = 2000, TextWrapping = TextWrapping.Wrap, AcceptsReturn = true, MaxHeight = 80, VerticalAlignment = VerticalAlignment.Center };
            var hint = Dropdown.Text("Reply\u2026", 13, Theme.Secondary, false);
            hint.IsHitTestVisible = false;
            hint.VerticalAlignment = VerticalAlignment.Center;
            var field = new Grid();
            field.Children.Add(hint);
            field.Children.Add(box);
            var arrow = Dropdown.Glyph("\uE724", 11, Brushes.White); // Send
            arrow.HorizontalAlignment = HorizontalAlignment.Center;
            arrow.VerticalAlignment = VerticalAlignment.Center;
            var sendButton = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(13), Background = Theme.Accent, Margin = new Thickness(8, 0, 0, 0), Child = arrow, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, ToolTip = "Send" };
            DockPanel.SetDock(sendButton, System.Windows.Controls.Dock.Right);
            var row = new DockPanel { Margin = new Thickness(0, 8, 0, 0) };
            row.Children.Add(sendButton);
            row.Children.Add(field);
            var frame = new Border { CornerRadius = new CornerRadius(17), Background = Theme.Fill, Padding = new Thickness(12, 4, 4, 4), Margin = new Thickness(0, 8, 0, 0), Child = row, Cursor = Cursors.IBeam };
            row.Margin = new Thickness(0);
            Action submit = () =>
            {
                string t = box.Text.Trim();
                if (t.Length == 0) return;
                close();
                if (Toasts.Reply(x.Aumid, send, t)) return;
                try { Clipboard.SetText(t); } catch { } // (couldn't send: the chat opens with the reply ready to paste)
                Notify.Open(x);
            };
            box.TextChanged += (s, e) => hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            box.PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; close(); }
                else if (e.Key == Key.Enter && (Keyboard.Modifiers & ModifierKeys.Shift) == 0) { e.Handled = true; submit(); }
            };
            sendButton.MouseLeftButtonUp += (s, e) => { e.Handled = true; submit(); };
            frame.MouseLeftButtonUp += (s, e) => e.Handled = true; // (typing in it isn't a click on the card: that opens the app)
            Action take = () => box.Dispatcher.BeginInvoke(DispatcherPriority.Input, new Action(() => { box.Focus(); Keyboard.Focus(box); }));
            if (focus) frame.Loaded += (s, e) => take();
            else frame.PreviewMouseLeftButtonDown += (s, e) => // a banner's field: the first click takes the keyboard (banners never do by themselves)
            {
                var banner = Window.GetWindow(frame) as Banner;
                if (banner != null && !banner.typing) { banner.Typing(); take(); }
            };
            return frame;
        }

        // A banner being replied to: it takes the keyboard (banners never take the focus otherwise), stays up while you
        // type, grows to fit the box, and goes when you click elsewhere
        bool typing;
        internal void Typing()
        {
            if (typing || closing) return;
            typing = true;
            life.Stop();
            Native.SetWindowLong(Handle, -20, Native.GetWindowLong(Handle, -20) & ~0x08000000); // GWL_EXSTYLE, WS_EX_NOACTIVATE off
            Deactivated += (s, e) => { if (typing) { typing = false; Dismiss(); } };
            Activate();
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() =>
            {
                if (closing) return;
                pile.Measure(new Size(Width0, double.PositiveInfinity));
                cardHeight = pile.Children[0].DesiredSize.Height;
                Root.Height = pile.DesiredSize.Height;
                Height = Root.Height + 2 * Shadow;
                PlaceCard();
                Restack();
            }));
        }

        // The card inside a banner and in Notification Center. count > 1: a stack (several from this app in a row): "3 new"
        // next to the app name. toast: its buttons (Answer / Decline, Mark as read…) go under the message; each does what
        // Windows' own would
        // banner: the v2 banner look (the sender / title in bold with the time beside it, a 2-line preview, the reply field
        // in the card, at most 2 buttons); Notification Center keeps the app name line above
        public static Border Card(Note x, Action open, Action close, int count = 1, ToastInfo toast = null, bool banner = false)
        {
            var app = new Image { Width = 34, Height = 34, Clip = new RectangleGeometry(new Rect(0, 0, 34, 34), 8, 8) }; // (a rounded square)
            RenderOptions.SetBitmapScalingMode(app, BitmapScalingMode.HighQuality);
            app.Source = AppIcon(x);
            var icon = new Grid { Width = 34, Height = 34, Margin = new Thickness(0, 2, 12, 0), VerticalAlignment = VerticalAlignment.Top };
            icon.Children.Add(app);
            // The sender's photo (when the notification has one) replaces the app icon, which moves to a small badge
            var iconRef = new WeakReference(icon);
            if (x.Id != 0) Photos.For(x, photo =>
            {
                var target = iconRef.Target as Grid;
                if (target == null) return;
                ImageSource original = ((Image)target.Children[0]).Source;
                target.Children.Clear();
                target.Children.Add(new System.Windows.Shapes.Ellipse { Fill = new ImageBrush(photo) { Stretch = Stretch.UniformToFill } });
                var badge = new Image { Source = original, Width = 15, Height = 15, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, -3, -3) };
                RenderOptions.SetBitmapScalingMode(badge, BitmapScalingMode.HighQuality);
                target.Children.Add(badge);
                GlassWindow.Fade(target, 1, 1);
            });
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            var head = new DockPanel();
            var time = Dropdown.Text(Ago(x.When), 11.5, Theme.Secondary, false);
            // A reply box can't be typed into from here yet, so on hover this opens the app at this notification (its
            // conversation). It used to open Windows' own list with Win+N, which often showed nothing
            var actions = Theme.Hover(new Border { CornerRadius = new CornerRadius(6), Padding = new Thickness(7, 1, 7, 2), Child = Dropdown.Text("Reply in app", 11, Theme.Primary, false), Visibility = Visibility.Collapsed, Cursor = Cursors.Hand }, Theme.Fill);
            actions.MouseLeftButtonUp += (s, e) => { e.Handled = true; Dropdown.CloseAll(); Toasts.Open(x); };
            var right = new Grid();
            right.Children.Add(time);
            right.Children.Add(actions);
            DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
            head.Children.Add(right);
            var text = new StackPanel();
            text.Children.Add(head);
            bool preview = Settings.Get("notify_preview", "always") != "never"; // (Settings > Notifications: off shows only the app)
            if (banner)
            {
                // the sender (or title) in bold with "now" beside it, then a 2-line preview
                actions.Visibility = Visibility.Collapsed;
                time.Margin = new Thickness(8, 1, 0, 0);
                var who = Dropdown.Text(preview && !string.IsNullOrEmpty(x.Title) ? x.Title : x.App, 13.5, Theme.Primary, true);
                who.TextTrimming = TextTrimming.CharacterEllipsis;
                head.Children.Add(who);
                string line = preview ? x.Body : "Notification";
                if (!string.IsNullOrEmpty(line)) text.Children.Add(Lines(Dropdown.Text(line, 13, Theme.Primary, false), 17.5, 2));
            }
            else
            {
                head.Children.Add(Dropdown.Text(count > 1 ? x.App + "  ·  " + count + " new" : x.App, 11.5, Theme.Secondary, false));
                // Long titles and messages wrap (title up to 2 lines, message up to 3) instead of running off as one line
                text.Children.Add(Lines(Dropdown.Text(preview ? x.Title : "Notification", 13.5, Theme.Primary, true), 18, 2));
                if (preview && !string.IsNullOrEmpty(x.Body)) text.Children.Add(Lines(Dropdown.Text(x.Body, 13, Theme.Primary, false), 17.5, 3));
            }
            var runnable = toast == null ? null : toast.Buttons.FindAll(b => Toasts.CanRun(x.Aumid, b.Args, b.Activation));
            ToastButton send = toast != null && toast.Reply != null && Toasts.CanRun(x.Aumid, toast.Reply.Args, toast.Reply.Activation) ? toast.Reply : null;
            bool field = banner && send != null; // a banner shows the reply field itself (its first click takes the keyboard)
            if (field) text.Children.Add(ReplyBox(x, send, close, false));
            else if (banner && runnable != null && runnable.Count > 2) runnable = runnable.GetRange(0, 2);
            if (!field && (send != null || (runnable != null && runnable.Count > 0)))
            {
                var buttons = new System.Windows.Controls.Primitives.UniformGrid { Rows = 1, Margin = new Thickness(0, 8, 0, 0) };
                if (send != null) // Reply: a box in the card, under the message; the text goes to the app as if typed in Windows' own notification
                {
                    var label = Dropdown.Text("Reply", 12.5, Theme.Primary, true);
                    label.HorizontalAlignment = HorizontalAlignment.Center;
                    var button = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 5, 8, 6), Margin = new Thickness(0, 0, 6, 0), Child = label, Cursor = Cursors.Hand }, Theme.Fill);
                    button.MouseLeftButtonUp += (s, e) =>
                    {
                        e.Handled = true;
                        buttons.Visibility = Visibility.Collapsed;
                        text.Children.Add(ReplyBox(x, send, close));
                        var up = Window.GetWindow(button) as Banner;
                        if (up != null) up.Typing(); else { Window w = Window.GetWindow(button); if (w != null) w.Activate(); }
                    };
                    buttons.Children.Add(button);
                }
                if (runnable == null) runnable = new List<ToastButton>();
                foreach (ToastButton tb in runnable)
                {
                    ToastButton b = tb;
                    var label = Dropdown.Text(b.Text, 12.5, Theme.Primary, true);
                    label.HorizontalAlignment = HorizontalAlignment.Center;
                    label.TextTrimming = TextTrimming.CharacterEllipsis;
                    var button = Theme.Hover(new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 5, 8, 6), Margin = new Thickness(0, 0, 6, 0), Child = label, Cursor = Cursors.Hand }, Theme.Fill);
                    button.MouseLeftButtonUp += (s, e) =>
                    {
                        e.Handled = true; // (not a click on the card)
                        if (!Toasts.Activate(x.Aumid, b.Args, b.Activation)) Notify.Open(x);
                        close();
                    };
                    buttons.Children.Add(button);
                }
                text.Children.Add(buttons);
            }
            var dp = new DockPanel();
            dp.Children.Add(icon);
            dp.Children.Add(text);
            var grid = new Grid();
            grid.Children.Add(dp);
            var x1 = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(11), Background = Theme.FillHover, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(-8, -8, 0, 0), Opacity = 0, Child = Dropdown.Glyph("", 9, Theme.Primary), Cursor = Cursors.Hand };
            x1.MouseLeftButtonUp += (s, e) => { close(); e.Handled = true; };
            grid.Children.Add(x1);
            var card = new Border { Padding = new Thickness(14, 12, 14, 12), CornerRadius = new CornerRadius(16), Background = Brushes.Transparent, Child = grid, Cursor = Cursors.Hand };
            card.MouseEnter += (s, e) => { x1.Opacity = 1; if (banner) return; actions.Visibility = Visibility.Visible; time.Visibility = Visibility.Hidden; };
            card.MouseLeave += (s, e) => { x1.Opacity = 0; if (banner) return; actions.Visibility = Visibility.Collapsed; time.Visibility = Visibility.Visible; };
            card.MouseLeftButtonUp += (s, e) => open();
            return card;
        }

        public static ImageSource AppIcon(Note x)
        {
            return (!string.IsNullOrEmpty(x.Aumid) ? Icons.Get("shell:AppsFolder\\" + x.Aumid, 64) : null) ?? IconLayer.AppsIcon();
        }

        static TextBlock Lines(TextBlock t, double lineHeight, int lines)
        {
            t.TextWrapping = TextWrapping.Wrap;
            t.LineStackingStrategy = LineStackingStrategy.BlockLineHeight;
            t.LineHeight = lineHeight;
            t.MaxHeight = lineHeight * lines; // the last line ends in "…" when there's more
            return t;
        }

        static string Ago(DateTime when)
        {
            TimeSpan t = DateTime.Now - when;
            return t.TotalMinutes < 1 ? "now" : t.TotalHours < 1 ? (int)t.TotalMinutes + "m ago" : t.TotalDays < 1 ? (int)t.TotalHours + "h ago" : when.ToString("d MMM");
        }
    }
}
