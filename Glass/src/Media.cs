// What's playing, read once for all of Glass (Now Bar, Now Playing widget, Control Center): Windows' own media
// controls (Spotify, YouTube in Chrome, ...). Title, artist, album art, playing or paused, and the song position
// (which runs on between Windows' updates). Changed fires on the UI thread whenever any of it changes.
using System;
using System.IO;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Windows.Media.Control;

namespace Glass
{
    public static class Media
    {
        static GlobalSystemMediaTransportControlsSessionManager manager;
        static GlobalSystemMediaTransportControlsSession session;
        public static string Title, Artist, Album, App;   // App: the playing app's AUMID (to open it); Album: null when unknown
        public static bool? Shuffle; // null: the app offers Windows no shuffle switch
        public static global::Windows.Media.MediaPlaybackAutoRepeatMode? Repeat; // None / List / Track; null: the app offers Windows no repeat switch
        public static bool Playing;
        public static ImageSource Art;
        public static TimeSpan Duration;
        static TimeSpan position;
        static DateTime positionAt;
        static string lastTrack, artFor; // artFor: the song whose cover is loading or loaded
        public static event Action Changed;

        internal static bool Pretend; // (the bar's off-screen pictures: a song without a player)
        public static bool Has { get { return (session != null || Pretend) && !string.IsNullOrEmpty(Title); } }

        // The song position now: Windows reports it only now and then, so it's moved on by the time since
        public static TimeSpan Position
        {
            get
            {
                TimeSpan p = Playing ? position + (DateTime.UtcNow - positionAt) : position;
                return Duration > TimeSpan.Zero && p > Duration ? Duration : p < TimeSpan.Zero ? TimeSpan.Zero : p;
            }
        }

        public static void Start()
        {
            if (manager != null) return;
            try
            {
                WinRt.Then(GlobalSystemMediaTransportControlsSessionManager.RequestAsync(), m =>
                {
                    manager = m;
                    manager.CurrentSessionChanged += (s, e) => App0(Attach);
                    Attach();
                });
            }
            catch (Exception e) { Log.Write("media: " + e.Message); }
        }

        static void App0(Action a) { Glass.App.Wpf.Dispatcher.BeginInvoke(a); }

        static void Attach()
        {
            GlobalSystemMediaTransportControlsSession s = manager.GetCurrentSession();
            if (s != session)
            {
                // The old session's listeners come off first: otherwise switching apps back and forth piled them up
                if (session != null)
                {
                    try { session.MediaPropertiesChanged -= onProps; session.PlaybackInfoChanged -= onPlayback; session.TimelinePropertiesChanged -= onTimeline; }
                    catch { } // (the app may have closed)
                }
                session = s;
                if (session != null)
                {
                    session.MediaPropertiesChanged += onProps;
                    session.PlaybackInfoChanged += onPlayback;
                    session.TimelinePropertiesChanged += onTimeline;
                }
            }
            Update();
        }

        static readonly global::Windows.Foundation.TypedEventHandler<GlobalSystemMediaTransportControlsSession, MediaPropertiesChangedEventArgs> onProps = (a, b) => App0(Update);
        static readonly global::Windows.Foundation.TypedEventHandler<GlobalSystemMediaTransportControlsSession, PlaybackInfoChangedEventArgs> onPlayback = (a, b) => App0(Update);
        static readonly global::Windows.Foundation.TypedEventHandler<GlobalSystemMediaTransportControlsSession, TimelinePropertiesChangedEventArgs> onTimeline = (a, b) => App0(() =>
        {
            TimeSpan before = Duration;
            Timeline();
            if (Duration != before) Tell(); // (the new song's length often comes after its title: lyrics need it)
        });

        static void Update()
        {
            try
            {
                if (session == null) { Title = Artist = Album = App = null; Shuffle = null; Repeat = null; Playing = false; Art = null; lastTrack = null; Tell(); return; }
                var info = session.GetPlaybackInfo();
                Playing = info.PlaybackStatus == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing;
                Shuffle = info.Controls.IsShuffleEnabled ? info.IsShuffleActive == true : (bool?)null;
                Repeat = info.Controls.IsRepeatEnabled ? info.AutoRepeatMode ?? global::Windows.Media.MediaPlaybackAutoRepeatMode.None : (global::Windows.Media.MediaPlaybackAutoRepeatMode?)null;
                App = session.SourceAppUserModelId;
                Timeline();
                var asked = session;
                WinRt.Then(session.TryGetMediaPropertiesAsync(), props =>
                {
                    if (asked != session) return; // (the music app changed meanwhile)
                    Title = props != null ? props.Title : null;
                    Artist = props == null ? null : string.IsNullOrEmpty(props.Artist) ? props.AlbumTitle : props.Artist;
                    Album = props == null || string.IsNullOrEmpty(props.Artist) || string.IsNullOrEmpty(props.AlbumTitle) ? null : props.AlbumTitle; // (no artist: the album already stands in for it)
                    string track = Title + "|" + Artist;
                    if (track != lastTrack)
                    {
                        lastTrack = track;
                        Art = null;
                        artFor = null;
                    }
                    // (also when the cover comes after the title, as browsers send it: it was never loaded then)
                    if (Art == null && artFor != track && props != null && props.Thumbnail != null) { artFor = track; LoadArt(props.Thumbnail, track); }
                    Tell();
                });
            }
            catch (Exception e) { Log.Write("media: " + e.Message); }
        }

        static void Timeline()
        {
            try
            {
                var t = session.GetTimelineProperties();
                Duration = t.EndTime - t.StartTime;
                position = t.Position - t.StartTime;
                // Windows stamps when it measured the position; a paused song stays put
                positionAt = t.LastUpdatedTime.UtcDateTime > DateTime.UtcNow.AddMinutes(-10) ? t.LastUpdatedTime.UtcDateTime : DateTime.UtcNow;
            }
            catch { Duration = TimeSpan.Zero; }
        }

        // Album art: the WinRT stream read into bytes with a DataReader (no .NET stream bridge needed)
        static void LoadArt(global::Windows.Storage.Streams.IRandomAccessStreamReference thumb, string track)
        {
            WinRt.Then(thumb.OpenReadAsync(), stream =>
            {
                uint size = (uint)Math.Min(stream.Size, 8 * 1024 * 1024);
                var reader = new global::Windows.Storage.Streams.DataReader(stream.GetInputStreamAt(0));
                WinRt.Then(reader.LoadAsync(size), got =>
                {
                    var bytes = new byte[got];
                    reader.ReadBytes(bytes);
                    reader.Dispose();
                    stream.Dispose();
                    if (track != lastTrack) return; // the song changed meanwhile
                    var bmp = new BitmapImage();
                    bmp.BeginInit();
                    bmp.CacheOption = BitmapCacheOption.OnLoad;
                    bmp.DecodePixelWidth = 160;
                    bmp.StreamSource = new MemoryStream(bytes);
                    bmp.EndInit();
                    bmp.Freeze();
                    Art = bmp;
                    Tell();
                });
            });
        }

        static void Tell() { if (Changed != null) Changed(); }

        public static void Toggle()
        {
            if (session == null) return;
            session.TryTogglePlayPauseAsync();
            position = Position; positionAt = DateTime.UtcNow; // the bar stops/starts from here
            Playing = !Playing; // shown at once; the app's own answer (PlaybackInfoChanged) confirms or corrects it
            Tell();
        }
        public static void Pause()
        {
            if (session == null) return;
            session.TryPauseAsync();
            position = Position; positionAt = DateTime.UtcNow;
            Playing = false;
            Tell();
        }
        public static void Next() { if (session != null) session.TrySkipNextAsync(); }
        public static void Previous() { if (session != null) session.TrySkipPreviousAsync(); }
        public static void Seek(TimeSpan to)
        {
            if (session == null) return;
            session.TryChangePlaybackPositionAsync(to.Ticks);
            position = to; positionAt = DateTime.UtcNow; // the bar jumps at once instead of waiting for Windows
            Tell();
        }
        public static void SetShuffle(bool on)
        {
            if (session == null || Shuffle == null) return;
            WinRt.Then(session.TryChangeShuffleActiveAsync(on), ok => { if (!ok) ReadControls(); }, ReadControls);
            Shuffle = on; // shown at once; PlaybackInfoChanged confirms or corrects it
            Tell();
        }
        // Repeat: off -> the list -> this song -> off (as the music apps' own button goes)
        public static void NextRepeat()
        {
            if (session == null || Repeat == null) return;
            var to = Repeat == global::Windows.Media.MediaPlaybackAutoRepeatMode.None ? global::Windows.Media.MediaPlaybackAutoRepeatMode.List
                : Repeat == global::Windows.Media.MediaPlaybackAutoRepeatMode.List ? global::Windows.Media.MediaPlaybackAutoRepeatMode.Track : global::Windows.Media.MediaPlaybackAutoRepeatMode.None;
            WinRt.Then(session.TryChangeAutoRepeatModeAsync(to), ok => { if (!ok) ReadControls(); }, ReadControls);
            Repeat = to; // shown at once; PlaybackInfoChanged confirms or corrects it
            Tell();
        }
        // The app refused a shuffle / repeat change (or the call failed): show what it really has again
        static void ReadControls()
        {
            try
            {
                if (session == null) return;
                var info = session.GetPlaybackInfo();
                Shuffle = info.Controls.IsShuffleEnabled ? info.IsShuffleActive == true : (bool?)null;
                Repeat = info.Controls.IsRepeatEnabled ? info.AutoRepeatMode ?? global::Windows.Media.MediaPlaybackAutoRepeatMode.None : (global::Windows.Media.MediaPlaybackAutoRepeatMode?)null;
                Tell();
            }
            catch (Exception e) { Log.Write("media: " + e.Message); }
        }
        public static void OpenApp() { if (App != null) Catalog.Open("shell:AppsFolder\\" + App); }
    }
}
