// Small confirmations (macOS-style): a glass pill under the menu bar, centred: an icon, what just happened, and Undo when
// it can be undone ("Moved 3 items to the Trash  Undo"). The same kind again while it shows merges into it ("3 items
// copied"; Undo then undoes them all). It leaves after 3 s; the mouse over it keeps it. Springs in, fades out.
// One window, made once and then parked off-screen between uses, so showing it is a glass read off the UI thread
// (ReadGlassFor) and a move, never a new window (that froze the screen 150-240 ms) or a ShowWindow. Not over a game.
//
// Undo for the Recycle Bin: Restore(paths) moves each item back from its $Recycle.Bin record (the newest one whose $I
// file names that path) in a copy of Glass started as you ("Glass.exe --desktop untrash|<list>"), like Explorer's Restore.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public static class Confirmations
    {
        static Pill pill;
        static string kind;           // what the shown pill is about ("trash", "copy"...)
        static int count;
        static Action undo;
        static readonly DispatcherTimer leave = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };

        // what: its kind (the same kind merges); glyph: a Segoe Fluent icon; items: how many this time; say: the text for
        // the total so far ("3 items copied"); undoIt: null when it can't be undone. Call on the UI thread.
        public static string Items(int n) { return n == 1 ? "1 item" : n + " items"; }

        public static void Show(string what, string glyph, int items, Func<int, string> say, Action undoIt)
        {
            if (Glass.Focus.GameHold() != null || Glass.Focus.Fullscreen()) return;
            bool merge = pill != null && pill.Up && kind == what;
            count = (merge ? count : 0) + Math.Max(1, items);
            kind = what;
            if (merge && undo != null && undoIt != null) { Action before = undo; undo = () => { before(); undoIt(); }; }
            else undo = merge && undoIt == null ? null : undoIt;
            if (pill == null) pill = new Pill();
            pill.Set(glyph, say(count), undo != null);
            leave.Stop();
            leave.Tick -= Leave; leave.Tick += Leave;
            leave.Start();
        }

        static void Leave(object s, EventArgs e) { leave.Stop(); if (pill != null && !pill.IsMouseOver) pill.Down(); }
        internal static void Hovered(bool over) { leave.Stop(); if (!over) leave.Start(); }
        internal static void Undo()
        {
            leave.Stop();
            Action u = undo;
            undo = null;
            if (pill != null) pill.Down();
            if (u != null) try { u(); } catch (Exception e) { Log.Write("confirmation undo: " + e.GetType().Name); }
        }

        // ---------------------------------------------------------- Undo for the Recycle Bin

        // Puts these files and folders back where they were (as you, not as admin). since: when this trash action started
        // (DateTime.UtcNow.ToFileTimeUtc()), so only its own records come back, never an older one with the same path
        public static void Restore(IEnumerable<string> paths, long since)
        {
            string list = Path.Combine(Path.GetTempPath(), "glass-untrash-" + DateTime.UtcNow.Ticks + ".txt");
            File.WriteAllLines(list, new[] { "since:" + since }.Concat(paths));
            if (!Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--desktop \"untrash|" + list + "\"")) Log.Write("undo trash: couldn't start the helper");
        }

        // In the helper: each path's newest $Recycle.Bin record ($I: version 2, size, deletion time, name length, the path)
        // made by this trash action (Fresh) gives its $R twin, which goes back to that path unless something is there now.
        // A big folder may still be on its way into the bin: wait (up to 10 s) while it's still there and no record is in
        internal static void Untrash(string list)
        {
            try
            {
                string[] lines;
                try { lines = File.ReadAllLines(list); } catch (Exception e) { Log.Write("undo trash: " + e.GetType().Name); return; }
                long since = 0;
                if (lines.Length > 0 && lines[0].StartsWith("since:")) long.TryParse(lines[0].Substring(6), out since);
                string sid = System.Security.Principal.WindowsIdentity.GetCurrent().User.Value;
                DateTime until = DateTime.UtcNow.AddSeconds(10);
                foreach (string path in lines.Where(p => p.Length > 3 && !p.StartsWith("since:")))
                {
                    try
                    {
                        string bin = Path.Combine(Path.GetPathRoot(path), "$Recycle.Bin", sid);
                        string best = null;
                        while (true)
                        {
                            bool there = File.Exists(path) || Directory.Exists(path);
                            best = there || !Directory.Exists(bin) ? null : Newest(bin, path, since);
                            if (best != null || DateTime.UtcNow > until) break;
                            if (!there && since == 0) break; // (no time to match: nothing to wait for)
                            System.Threading.Thread.Sleep(250);
                        }
                        if (best == null) continue;
                        string data = Path.Combine(bin, "$R" + Path.GetFileName(best).Substring(2));
                        if (Directory.Exists(data)) Directory.Move(data, path);
                        else if (File.Exists(data)) File.Move(data, path);
                        else continue;
                        File.Delete(best);
                    }
                    catch { } // (in use, or the bin changed meanwhile: left in the bin)
                }
            }
            finally { try { File.Delete(list); } catch { } }
        }

        static string Newest(string bin, string path, long since)
        {
            string best = null; long newest = 0;
            foreach (string info in Directory.GetFiles(bin, "$I*"))
            {
                string original; long when;
                if (ReadRecord(info, out original, out when) && string.Equals(original, path, StringComparison.OrdinalIgnoreCase) && Fresh(when, since) && when > newest) { newest = when; best = info; }
            }
            return best;
        }

        // A record belongs to this trash action when it's no older than its start (2 s of slack for the clock)
        internal static bool Fresh(long when, long since) { return since == 0 || when >= since - 20000000L; }

        internal static bool ReadRecord(string file, out string original, out long when)
        {
            original = null; when = 0;
            byte[] b = File.ReadAllBytes(file);
            if (b.Length < 28) return false;
            long version = BitConverter.ToInt64(b, 0);
            when = BitConverter.ToInt64(b, 16);
            if (version == 2)
            {
                int chars = BitConverter.ToInt32(b, 24);
                if (chars <= 0 || 28 + chars * 2 > b.Length) return false;
                original = System.Text.Encoding.Unicode.GetString(b, 28, chars * 2).TrimEnd('\0');
            }
            else if (version == 1 && b.Length >= 24 + 520) original = System.Text.Encoding.Unicode.GetString(b, 24, 520).TrimEnd('\0'); // (Windows Vista-8: a fixed 260 characters)
            else return false;
            return original.Length > 0;
        }

        // Self-check without touching the bin: a made-up version 2 record reads back its path and time
        public static string Check()
        {
            string path = @"C:\Users\Test\Desktop\a file.txt", tmp = Path.Combine(Path.GetTempPath(), "glass-record-check.bin");
            var b = new List<byte>();
            b.AddRange(BitConverter.GetBytes(2L)); b.AddRange(BitConverter.GetBytes(1234L)); b.AddRange(BitConverter.GetBytes(5678L));
            b.AddRange(BitConverter.GetBytes(path.Length + 1)); b.AddRange(System.Text.Encoding.Unicode.GetBytes(path + "\0"));
            try
            {
                File.WriteAllBytes(tmp, b.ToArray());
                string got; long when;
                long now = DateTime.UtcNow.ToFileTimeUtc();
                bool ok = ReadRecord(tmp, out got, out when) && got == path && when == 5678
                    && Fresh(now, now) && Fresh(now - 10000000L, now) && !Fresh(now - 7L * 24 * 3600 * 10000000L, now); // (last week's same-named file stays in the bin)
                return (ok ? "PASS" : "FAIL") + " confirmations: a Recycle Bin record reads back its place";
            }
            finally { try { File.Delete(tmp); } catch { } }
        }

        // ---------------------------------------------------------- the pill

        class Pill : GlassWindow
        {
            readonly TextBlock icon = new TextBlock { FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 15, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 9, 0) };
            readonly TextBlock text = new TextBlock { FontFamily = Theme.Text, FontSize = 13.5, VerticalAlignment = VerticalAlignment.Center };
            readonly Border undoButton;
            readonly StackPanel row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(16, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
            const double High = 40;
            public bool Up;   // showing (or springing in), not parked
            bool going;

            public Pill()
            {
                GpuSeeThrough = true;
                NoActivate = true;
                ShowActivated = false;
                Topmost = true;
                ShowInTaskbar = false;
                MotionArea = "menus";
                Radius = High / 2;
                Milk = Dropdown.Look[1];
                Highlight = Dropdown.Look[2];
                Soften = (int)Dropdown.Look[0];
                icon.Foreground = Theme.Primary;
                text.Foreground = Theme.Primary;
                var label = new TextBlock { Text = "Undo", FontFamily = Theme.Text, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = Theme.Accent };
                undoButton = new Border { Child = label, Padding = new Thickness(10, 4, 10, 5), Margin = new Thickness(12, 0, 0, 0), CornerRadius = new CornerRadius(11), Background = Brushes.Transparent, Cursor = System.Windows.Input.Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
                Theme.Hover(undoButton, Brushes.Transparent);
                undoButton.MouseLeftButtonUp += (s, e) => { e.Handled = true; Confirmations.Undo(); };
                row.Children.Add(icon); row.Children.Add(text); row.Children.Add(undoButton);
                Root.Children.Add(row);
                Root.Height = High;
                Height = High + 2 * Shadow;
                Left = -30000; Top = 0; // (made and drawn off every screen once; parked there between uses)
                MouseEnter += (s, e) => Confirmations.Hovered(true);
                MouseLeave += (s, e) => Confirmations.Hovered(false);
            }

            public void Set(string glyph, string what, bool canUndo)
            {
                icon.Text = glyph;
                text.Text = what;
                undoButton.Visibility = canUndo ? Visibility.Visible : Visibility.Collapsed;
                row.Measure(new Size(double.PositiveInfinity, High));
                double w = Math.Ceiling(row.DesiredSize.Width + row.Margin.Left + row.Margin.Right);
                GlassWidth = Math.Max(160, w);
                if (!IsVisible) Show();
                if (Up && !going) return; // (merged into the one showing: same place, new text and width)
                Up = true; going = false;
                var at = new Rect(Math.Round((SystemParameters.PrimaryScreenWidth - Width) / 2), MenuBar.BarHeight + 6 - Shadow, Width, Height);
                ReadGlassFor(at, () => { if (!Up) return; Left = at.X; Top = at.Y; GrowFrom = new Point(0.5, 0); SpringIn(0.9); });
            }

            public void Down()
            {
                if (!Up || going) return;
                going = true;
                SpringOut(0.96, () => { if (!going) return; going = false; Up = false; Left = -30000; });
            }
        }
    }
}
