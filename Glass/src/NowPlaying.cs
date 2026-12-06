// Now Playing widget: whatever Windows' own media controls show (Spotify, YouTube in Chrome, ...), with album art,
// previous / play-pause / next, album-coloured bars, a progress bar you can click or drag, and the lyrics: the line
// being sung lights up word by word with the next one dimmer underneath. The glass takes a soft tint from the album
// art. Hidden when nothing is playing or paused. The music itself is read once for all of Glass (Media.cs).
using System;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glass
{
    public class NowPlayingWidget : WidgetWindow
    {
        public override string Key { get { return "music"; } }
        protected override void OnClick() { Media.OpenApp(); } // the app playing it
        protected override List<GlassMenu.Row> MenuRows() { return !Media.Has ? null : new List<GlassMenu.Row> { new GlassMenu.Row("Open the App Playing", OnClick) }; }
        readonly Border art = new Border { Width = 58, Height = 58, CornerRadius = new CornerRadius(6), Background = Theme.Fill, Margin = new Thickness(0, 0, 14, 0) };
        readonly TextBlock title = Text("", 14.5, Theme.Primary, FontWeights.SemiBold);
        readonly TextBlock artist = Text("", 12.5, Theme.Secondary, FontWeights.Normal);
        readonly TextBlock playGlyph;
        // Lyrics: fixed heights (2 lines for the sung one, 1 for the next) so the widget never resizes line to line
        readonly TextBlock now = Text("", 14, Theme.Primary, FontWeights.SemiBold), next = Text("", 12.5, Theme.Secondary, FontWeights.Normal);
        readonly StackPanel lyrics = new StackPanel { Margin = new Thickness(0, 8, 0, 0), Visibility = Visibility.Collapsed };
        readonly Grid track = new Grid { Height = 12, Margin = new Thickness(0, 10, 0, 0), Background = Brushes.Transparent, Cursor = System.Windows.Input.Cursors.Hand };
        readonly Border fill = new Border { Height = 4, CornerRadius = new CornerRadius(2), HorizontalAlignment = HorizontalAlignment.Left };
        readonly TextBlock at = Text("", 11, Theme.Secondary, FontWeights.Normal), left = Text("", 11, Theme.Secondary, FontWeights.Normal);
        readonly DispatcherTimer sing = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(200) };
        ImageSource shownArt;
        int line = -2;

        public NowPlayingWidget()
        {
            var dp = new DockPanel();
            DockPanel.SetDock(art, System.Windows.Controls.Dock.Left);
            dp.Children.Add(art);
            var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            col.Children.Add(title);
            col.Children.Add(artist);
            var row = new DockPanel { Margin = new Thickness(-6, 4, 0, 0) };
            var bars = new Bars(12, 15) { OnDesktop = true, Width = 58, Height = 22, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 0, 0) };
            DockPanel.SetDock(bars, System.Windows.Controls.Dock.Right);
            row.Children.Add(bars);
            var controls = new StackPanel { Orientation = Orientation.Horizontal };
            controls.Children.Add(Button("", Media.Previous));
            var play = Button("", Media.Toggle);
            playGlyph = (TextBlock)play.Child;
            controls.Children.Add(play);
            controls.Children.Add(Button("", Media.Next));
            row.Children.Add(controls);
            col.Children.Add(row);
            dp.Children.Add(col);
            Body.Children.Add(dp);

            // Progress: click or drag to jump in the song
            track.Children.Add(new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.FillHover });
            fill.Background = Theme.Primary;
            track.Children.Add(fill);
            Action<double> seek = x => { if (Media.Duration.TotalSeconds > 0 && track.ActualWidth > 0) Media.Seek(TimeSpan.FromSeconds(Media.Duration.TotalSeconds * Math.Max(0, Math.Min(1, x / track.ActualWidth)))); };
            track.MouseLeftButtonDown += (s, e) => { e.Handled = true; track.CaptureMouse(); seek(e.GetPosition(track).X); }; // (handled: not a drag of the widget)
            track.MouseMove += (s, e) => { if (track.IsMouseCaptured) seek(e.GetPosition(track).X); };
            track.MouseLeftButtonUp += (s, e) => { e.Handled = true; track.ReleaseMouseCapture(); };
            Body.Children.Add(track);
            var times = new DockPanel { Margin = new Thickness(0, 2, 0, 0) };
            DockPanel.SetDock(left, System.Windows.Controls.Dock.Right);
            times.Children.Add(left);
            times.Children.Add(at);
            Body.Children.Add(times);

            now.TextWrapping = TextWrapping.Wrap;
            now.LineStackingStrategy = LineStackingStrategy.BlockLineHeight;
            now.LineHeight = 18;
            now.MaxHeight = 36;
            now.VerticalAlignment = VerticalAlignment.Bottom; // a one-line lyric sits right above the next one
            var nowSlot = new Grid { Height = 36 };
            nowSlot.Children.Add(now);
            next.Height = 18;
            lyrics.Children.Add(nowSlot);
            lyrics.Children.Add(next);
            Body.Children.Add(lyrics);
            Body.Margin = new Thickness(14, 12, 14, 12);
            Media.Changed += Update;
            Lyrics.Changed += Sing;
            // Covered, full screen or the screen off: checked every 3 s instead of drawing 5 times a second (the look-around
            // walks the windows, so it isn't done every tick)
            int n = 0; bool seen = false;
            sing.Tick += (s, e) =>
            {
                if (!IsVisible) return;
                if (!seen || ++n % 15 == 0)
                {
                    RECT r;
                    seen = Spectrum.ScreenIsOn && !Glass.Focus.Fullscreen() && !Native.FullscreenInFront() && Native.GetWindowRect(Handle, out r) && (Widgets.OnTop || !Dock.Covered(r));
                    var want = TimeSpan.FromMilliseconds(seen ? 200 : 3000);
                    if (sing.Interval != want) sing.Interval = want;
                }
                if (seen) Sing();
            };
            Update();
        }

        Border Button(string glyph, Action run)
        {
            var b = new Border { Width = 30, Height = 26, CornerRadius = new CornerRadius(5), Background = Brushes.Transparent, Child = Glyph(glyph, 13, Theme.Primary) };
            ((TextBlock)b.Child).HorizontalAlignment = HorizontalAlignment.Center;
            b.MouseEnter += (s, e) => b.Background = Theme.FillHover;
            b.MouseLeave += (s, e) => b.Background = Brushes.Transparent;
            b.MouseLeftButtonDown += (s, e) => e.Handled = true; // don't start dragging the widget
            b.MouseLeftButtonUp += (s, e) => { try { run(); } catch (Exception ex) { Log.Write(ex); } e.Handled = true; };
            return b;
        }

        void Update()
        {
            if (!Media.Has) { Show(false); return; }
            playGlyph.Text = Media.Playing ? "" : "";
            title.Text = Media.Title;
            artist.Text = Media.Artist ?? "";
            if (Media.Art != shownArt) { shownArt = Media.Art; art.Background = Media.Art != null ? (Brush)new ImageBrush(Media.Art) { Stretch = Stretch.UniformToFill } : Theme.Fill; }
            ArtColors.Tint(Sheet, Radius, 1); // the glass takes the album's colours
            if (Media.Playing) sing.Start(); else sing.Stop();
            Sing();
            Show(true);
        }

        // Progress, and the line being sung (lyrics hidden when the song has no synced lyrics)
        void Sing()
        {
            TimeSpan p = Media.Position, d = Media.Duration;
            fill.Width = d.TotalSeconds > 0 && track.ActualWidth > 0 ? track.ActualWidth * Math.Min(1, p.TotalSeconds / d.TotalSeconds) : 0;
            at.Text = Clock(p);
            left.Text = d > TimeSpan.Zero ? "-" + Clock(d - p) : "";
            List<Lyrics.Line> l = Lyrics.Current;
            Visibility v = l == null ? Visibility.Collapsed : Visibility.Visible;
            if (lyrics.Visibility != v) lyrics.Visibility = v;
            if (l == null) { line = -2; return; }
            TimeSpan t = p + Lyrics.Offset + TimeSpan.FromMilliseconds(250); // a hair early reads better
            int i = Lyrics.At(l, t);
            string text = i >= 0 ? l[i].Text : "";
            if (i != line)
            {
                line = i;
                NowCard.Glide(now, text.Length > 0 ? text : "♪"); // (a note through the intro and instrumental parts)
                now.Tag = null; // (the word-by-word colouring starts over)
                NowCard.Glide(next, i + 1 < l.Count ? l[i + 1].Text : "");
            }
            if (text.Length > 0)
            {
                TimeSpan end = i + 1 < l.Count ? l[i + 1].At : l[i].At + TimeSpan.FromSeconds(5);
                LyricReel.Words(now, text, (t - l[i].At).TotalSeconds / Math.Max(0.3, Math.Min((end - l[i].At).TotalSeconds, 0.9 + 0.075 * text.Length)));
            }
        }

        static string Clock(TimeSpan t) { if (t < TimeSpan.Zero) t = TimeSpan.Zero; return (int)t.TotalMinutes + ":" + t.Seconds.ToString("00"); }

        // The glass behind a window can't fade, so the card is shown or hidden as a whole
        void Show(bool on)
        {
            if (on && !IsVisible && !Widgets.Off && Allowed)
            {
                // Shown windows start in front of every app until Glass puts them back on the desktop, which it can't
                // while a screenshot tool is open: it waits until the screenshot is done
                if (Widgets.Capturing()) { if (later == null) { later = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) }; later.Tick += (s, e) => { later.Stop(); Update(); }; } later.Start(); return; }
                Show(); SpringIn(0.96); if (App.Widgets != null) App.Widgets.Settle();
            }
            else if (!on && IsVisible) SpringOut(0.97, Hide);
        }

        System.Windows.Threading.DispatcherTimer later;

        public bool HasMedia { get { return Media.Has; } }
        public bool Allowed = true; // removed in the widget gallery: stays away even when music plays
    }
}
