// Glass shows volume and brightness at the top right, and microphone status at the top center.
// Explorer's and G-Helper's duplicate popups are briefly masked while Glass identifies what changed (in games, G-Helper's shows).
using System;
using System.Management;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace Glass
{
    public class Hud : GlassWindow
    {
        static Hud current;
        static WinEventProc osdProc;         // kept alive while hooked
        static DateTime lastHudChange, powerChanged; // changes with a Glass indicator, and last plug/unplug
        static ManagementEventWatcher bright; // kept alive while watching
        readonly TextBlock glyph = Dropdown.Glyph("", 15, Theme.Primary), pct = Dropdown.Text("", 12.5, Theme.Primary, true);
        readonly TextBlock micLabel = Dropdown.Text("", 12.5, Theme.Primary, true);
        readonly Grid track = new Grid { Width = Track, Height = 6, Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        readonly TranslateTransform fillMove = new TranslateTransform { X = -Track };
        readonly Border fill = new Border { CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left, Background = Theme.Primary };
        readonly DispatcherTimer life = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1500) };
        const double W = 230, Track = 120;
        bool hiding;

        public static void Start()
        {
            Volume.Changed += () => { Pop(Volume.Muted ? 0 : Volume.Notified, true); Click(); };
            Volume.MicChanged += muted => Pop(0, false, muted);
            Volume.WatchMic();
            var micDevices = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
            micDevices.Tick += (s, e) => Volume.WatchMic();
            micDevices.Start();
            Microsoft.Win32.SystemEvents.PowerModeChanged += (s, e) => powerChanged = DateTime.UtcNow;
            try
            {
                bright = new ManagementEventWatcher(new ManagementScope(@"root\wmi"), new EventQuery("SELECT * FROM WmiMonitorBrightnessEvent"));
                bright.EventArrived += (s, e) =>
                {
                    int b = Convert.ToInt32(e.NewEvent["Brightness"]);
                    App.Wpf.Dispatcher.BeginInvoke(new Action(() =>
                    {
                        // Not Windows dimming an idle screen, nor the brightness switching with the charger plugged/unplugged
                        if (Native.IdleSeconds() < 20 && (DateTime.UtcNow - powerChanged).TotalSeconds > 3) Pop(b / 100.0, false);
                    }));
                };
                var w = bright;
                System.Threading.ThreadPool.QueueUserWorkItem(_ => { try { w.Start(); } catch (Exception e) { Log.Write(e); } }); // (WMI can take 20 s+ to connect at login: the freeze guard read that as a hang)
            }
            catch (Exception e) { Log.Write(e); }
            // If there was no corresponding Glass status change, restore the Windows notice after 0.7 s.
            // The popup gets an empty visible area instead of being hidden: hiding flashed while a key is held (Explorer
            // shows it again on every step), an empty area stays invisible however often it's shown (tested: 0 of 38 samples)
            osdProc = (hook, ev, h, obj, child, thread, time) =>
            {
                if (obj != 0) return;
                bool helper = HelperOsd(h);
                if (!helper && !WindowsOsd(h)) return;
                // In a game G-Helper's popup is the one you see (Glass's stays out of games): its window is reused, so un-blank it
                if (helper && Glass.Focus.Gaming()) { Native.SetWindowRgn(h, IntPtr.Zero, true); return; }
                IntPtr region = Native.CreateRectRgn(0, 0, 0, 0);
                if (region == IntPtr.Zero) return;
                if (Native.SetWindowRgn(h, region, true) == 0) { Native.DeleteObject(region); return; }
                lock (blankedOsds) { blankedOsds.RemoveWhere(w => !Native.IsWindow(w)); blankedOsds.Add(h); }
                DateTime blanked = DateTime.UtcNow;
                var later = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(700) };
                later.Tick += (s, e) =>
                {
                    later.Stop();
                    if (GlassHandledPopup(lastHudChange, blanked) || !Native.IsWindow(h)) return;
                    Native.SetWindowRgn(h, IntPtr.Zero, true); // an unrelated Windows notice
                };
                later.Start();
            };
            Native.SetWinEventHook(0x8000, 0x8002, IntPtr.Zero, osdProc, 0, 0, Native.WINEVENT_OUTOFCONTEXT | Native.WINEVENT_SKIPOWNPROCESS); // created..shown
        }

        // Popups blanked since start: their windows are reused and the empty area outlives Glass, so it's put back when
        // Glass quits, crashes or the freeze guard ends it (any thread: no WPF here)
        static readonly System.Collections.Generic.HashSet<IntPtr> blankedOsds = new System.Collections.Generic.HashSet<IntPtr>();
        public static void Unblank()
        {
            IntPtr[] list;
            lock (blankedOsds) { list = new IntPtr[blankedOsds.Count]; blankedOsds.CopyTo(list); blankedOsds.Clear(); }
            foreach (IntPtr h in list) if (Native.IsWindow(h)) Native.SetWindowRgn(h, IntPtr.Zero, true);
        }

        static bool GlassHandledPopup(DateTime changed, DateTime blanked)
        {
            return changed >= blanked.AddMilliseconds(-300);
        }

        // Explorer's hardware popup: that class, no title, from Explorer, popup-sized at the
        // bottom of the screen (or not placed yet, the moment it's created)
        static bool WindowsOsd(IntPtr h)
        {
            if (Native.ClassOf(h) != "XamlExplorerHostIslandWindow" || Native.GetWindowTextLength(h) != 0) return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid);
            if (exe == null || !exe.EndsWith("\\explorer.exe", StringComparison.OrdinalIgnoreCase)) return false;
            RECT r;
            if (!Native.GetWindowRect(h, out r) || r.Width == 0) return true;
            var screen = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
            return r.Width < screen.Width / 2 && r.Bottom >= screen.Bottom - 40;
        }

        // G-Helper's popup (mic on/off, modes): outside games blanked like Explorer's when Glass shows the same change
        static bool HelperOsd(IntPtr h)
        {
            if (!Native.ClassOf(h).StartsWith("WindowsForms10.", StringComparison.Ordinal) || Native.Title(h) != "FloatingNativeWindow") return false;
            int pid; Native.GetWindowThreadProcessId(h, out pid);
            string exe = Native.ProcessPath(pid);
            return exe != null && exe.EndsWith("\\GHelper.exe", StringComparison.OrdinalIgnoreCase);
        }

        public static void ShowForShot() { Pop(0.6, true); } // --shot

        // Volume click sound (Settings > General): a soft click at the new level, like macOS. Not while muted or in a
        // game, at most every 120 ms while a key is held
        static System.Media.SoundPlayer click;
        static DateTime clicked;
        static void Click()
        {
            if (!Settings.On("volume_click", false) || Volume.Muted || Glass.Focus.GameHold() != null || (DateTime.UtcNow - clicked).TotalMilliseconds < 120) return;
            clicked = DateTime.UtcNow;
            try
            {
                if (click == null)
                {
                    string f = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), @"Media\Windows Navigation Start.wav");
                    if (!System.IO.File.Exists(f)) return;
                    click = new System.Media.SoundPlayer(f);
                    click.Load();
                }
                click.Play();
            }
            catch (Exception e) { Log.Write("volume click: " + e.GetType().Name); }
        }

        static void Pop(double level, bool volume, bool? micMuted = null)
        {
            if (Glass.Focus.Gaming() || (!micMuted.HasValue && Dropdown.IsOpen)) return; // (fullscreen video still gets it; games don't)
            lastHudChange = DateTime.UtcNow; // Windows' own popup is hidden only when Glass's shows
            // iPhone style: in the island while it's on screen (the box is still there for full-screen video, a hidden bar)
            if (Theme.IPhone && NowBar.Current != null)
            {
                double l = Math.Max(0, Math.Min(1, level));
                string g = micMuted.HasValue ? (micMuted.Value ? "\uEC54" : "\uE720") : volume ? (l < 0.01 ? "\uE74F" : "\uE767") : "\uE706"; // mic off / on, mute, speaker, sun
                string label = micMuted.HasValue ? (micMuted.Value ? "Mic muted" : "Mic on") : (int)Math.Round(l * 100) + "%";
                if (NowBar.Current.Alert(g, label, micMuted.HasValue ? -1 : l, micMuted == true))
                {
                    if (current != null && current.IsVisible && !current.hiding) current.Away(); // (the box from a moment ago goes)
                    return;
                }
            }
            if (current == null) current = new Hud();
            current.Set(level, volume, micMuted);
        }

        public static string MicCheck()
        {
            Volume.WatchMic();
            var hud = new Hud();
            try
            {
                hud.SetContents(0, false, true);
                double screenWidth = SystemParameters.PrimaryScreenWidth;
                bool ok = Volume.MicAvailable && ReferenceEquals(hud.BackdropFill, Theme.Bar) &&
                    hud.micLabel.Text == "Mic muted" && hud.track.Visibility == Visibility.Collapsed &&
                    hud.pct.Visibility == Visibility.Collapsed && Math.Abs(hud.Left + hud.Width / 2 - screenWidth / 2) < 0.1;
                hud.SetContents(0, false, false);
                ok &= hud.micLabel.Text == "Mic on" && hud.micLabel.Visibility == Visibility.Visible;
                hud.SetContents(0.5, true, null);
                ok &= hud.micLabel.Visibility == Visibility.Collapsed && hud.track.Visibility == Visibility.Visible && hud.pct.Text == "50%" &&
                    Math.Abs(hud.Left + hud.Width - (screenWidth + Shadow - 12)) < 0.1;
                DateTime blanked = DateTime.UtcNow;
                ok &= GlassHandledPopup(blanked.AddMilliseconds(100), blanked) && GlassHandledPopup(blanked.AddMilliseconds(-100), blanked) &&
                    !GlassHandledPopup(blanked.AddMilliseconds(-700), blanked);
                return (ok ? "PASS" : "FAIL") + " mic indicator: first-frame background, centered labels, duplicate popup timing, and right-side volume display";
            }
            finally { hud.Close(); }
        }

        Hud()
        {
            Topmost = true;
            NoActivate = true;
            ClickThrough = true;
            ShowActivated = false;
            Radius = 18;
            BackdropFill = Theme.Bar;
            Milk = Dropdown.Look[1];
            Highlight = Dropdown.Look[2];
            Soften = (int)Dropdown.Look[0];
            var row = new DockPanel { Margin = new Thickness(14, 10, 14, 10) };
            glyph.Width = 20;
            DockPanel.SetDock(glyph, System.Windows.Controls.Dock.Left);
            pct.Width = 38;
            pct.TextAlignment = TextAlignment.Right;
            DockPanel.SetDock(pct, System.Windows.Controls.Dock.Right);
            track.Children.Add(new Border { CornerRadius = new CornerRadius(3), Background = Theme.Fill });
            track.Children.Add(fill);
            // the level is the full-width fill slid left inside the rounded track (a transform: no layout as it glides)
            fill.Width = Track;
            fill.RenderTransform = fillMove;
            track.Clip = new RectangleGeometry(new Rect(0, 0, Track, 6), 3, 3);
            row.Children.Add(glyph);
            row.Children.Add(pct);
            DockPanel.SetDock(track, System.Windows.Controls.Dock.Left);
            row.Children.Add(track);
            micLabel.Margin = new Thickness(8, 0, 0, 0);
            micLabel.VerticalAlignment = VerticalAlignment.Center;
            micLabel.Visibility = Visibility.Collapsed;
            row.Children.Add(micLabel);
            Root.Children.Add(row);
            GlassWidth = W;
            row.Measure(new Size(W, double.PositiveInfinity));
            Root.Height = row.DesiredSize.Height;
            Height = Root.Height + 2 * Shadow;
            Top = (MenuBar.Current != null && !MenuBar.Current.Off ? MenuBar.BarHeight : 0) + 8 - Shadow;
            life.Tick += (s, e) => Away();
        }

        void Away() { life.Stop(); hiding = true; SpringOut(0.96, () => { if (hiding) { Hide(); hiding = false; } }); } // (not if it popped up again meanwhile)

        DateTime turnedAt;

        void SetContents(double level, bool volume, bool? micMuted)
        {
            double screenWidth = SystemParameters.PrimaryScreenWidth;
            Left = micMuted.HasValue ? (screenWidth - Width) / 2 : screenWidth - W - 12 - Shadow;
            track.Visibility = pct.Visibility = micMuted.HasValue ? Visibility.Collapsed : Visibility.Visible;
            micLabel.Visibility = micMuted.HasValue ? Visibility.Visible : Visibility.Collapsed;
            // Settings > General "Icon Colours": brightness yellow, volume blue, the mic red when muted
            bool tint = IconColors.On("hud");
            glyph.Foreground = tint && micMuted == true ? IconColors.Brush(IconColors.Red) : tint && micMuted == null && !volume ? IconColors.Brush(IconColors.Yellow) : Theme.Primary;
            fill.Background = tint ? IconColors.Brush(volume ? IconColors.Blue : IconColors.Yellow) : Theme.Primary;
            if (micMuted.HasValue)
            {
                glyph.Text = "\uE720";
                micLabel.Text = micMuted.Value ? "Mic muted" : "Mic on";
                return;
            }
            level = Math.Max(0, Math.Min(1, level));
            glyph.Text = volume ? (level < 0.01 ? "" : "") : ""; // mute, speaker, sun
            double from = fillMove.X, to = Track * (level - 1);
            fillMove.BeginAnimation(TranslateTransform.XProperty, null);
            fillMove.X = to;
            // brightness (Settings > Animations): the bar glides to the new level (2nd: the sun's rays spin and grow)
            if (!volume && Motion.Rich("brightness"))
            {
                if (Motion.Style("brightness") == 1) { if ((DateTime.UtcNow - turnedAt).TotalMilliseconds > Motion.Ms("brightness", 480)) { turnedAt = DateTime.UtcNow; Motion.Turn(glyph, "brightness", -60, 500, 0.75, 1.12, 1); } } // (a held key: not restarted on every step)
                else if (IsVisible && !hiding) fillMove.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(from, to, TimeSpan.FromMilliseconds(Motion.Ms("brightness", 450))) { EasingFunction = Motion.Standard, FillBehavior = FillBehavior.Stop });
            }
            pct.Text = (int)Math.Round(level * 100) + "%";
        }

        void Set(double level, bool volume, bool? micMuted)
        {
            double oldLeft = Left;
            SetContents(level, volume, micMuted);
            if (!IsVisible || oldLeft != Left)
            {
                BackdropFill = Theme.Bar;
                if (IsVisible) QueueBackdrop();
            }
            life.Stop();
            life.Start();
            if (!IsVisible || hiding)
            {
                hiding = false; Show();
                if (!volume && !micMuted.HasValue && Motion.Rich("brightness") && Motion.Style("brightness") == 0) Rise(6, "brightness", 200); // (rises in)
                else SpringIn(0.94);
            }
        }
    }
}
